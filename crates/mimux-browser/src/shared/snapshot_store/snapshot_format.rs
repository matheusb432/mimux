//! The stored text of a snapshot: named protobuf messages behind a format version and the wire
//! contract that encoded them, in Base64 so browser storage keeps it as plain text.

use std::collections::BTreeMap;

use base64::Engine as _;
use prost::Message as _;

/// Changes when the envelope below changes; an older or newer snapshot is discarded.
const SNAPSHOT_FORMAT_VERSION: u32 = 1;
/// Bounds one computer's snapshot in browser storage, whose quota every key of the origin shares.
pub(crate) const SNAPSHOT_TEXT_LENGTH_MAX: usize = 512 * 1024;

#[derive(Clone, PartialEq, prost::Message)]
struct StoredSnapshot {
    #[prost(uint32, tag = "1")]
    format_version: u32,
    #[prost(string, tag = "2")]
    wire_contract: String,
    #[prost(int64, tag = "3")]
    saved_at_unix_ms: i64,
    #[prost(message, repeated, tag = "4")]
    entries: Vec<StoredEntry>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct StoredEntry {
    #[prost(string, tag = "1")]
    name: String,
    #[prost(bytes = "vec", tag = "2")]
    message: Vec<u8>,
}

/// Names one part of a snapshot, such as a query's answer; its owner decodes the message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct SnapshotEntryName(&'static str);

impl SnapshotEntryName {
    pub(crate) const fn new(name: &'static str) -> Self {
        Self(name)
    }

    pub(crate) const fn as_str(self) -> &'static str {
        self.0
    }
}

/// The encoded messages of a decoded snapshot, by entry name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SnapshotEntries(BTreeMap<String, Vec<u8>>);

impl SnapshotEntries {
    pub(crate) fn get(&self, name: SnapshotEntryName) -> Option<&[u8]> {
        self.0.get(name.as_str()).map(Vec::as_slice)
    }

    pub(crate) fn contains(&self, name: SnapshotEntryName) -> bool {
        self.0.contains_key(name.as_str())
    }

    pub(crate) fn insert(&mut self, name: SnapshotEntryName, message: Vec<u8>) {
        self.0.insert(name.as_str().to_owned(), message);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum SnapshotDecodeError {
    #[error("the snapshot exceeds its size bound")]
    TooLarge,
    #[error("the snapshot is not Base64 text")]
    Text,
    #[error("the snapshot is not a snapshot message")]
    Message,
    #[error("the snapshot has format {found}, not {SNAPSHOT_FORMAT_VERSION}")]
    FormatVersion { found: u32 },
    #[error("the snapshot was encoded for another wire contract")]
    WireContract,
}

/// Reads stored `text` written for `wire_contract`, rejecting any other format or contract, since
/// its messages may not decode the same way.
pub(crate) fn decode_snapshot(
    text: &str,
    wire_contract: &str,
) -> Result<SnapshotEntries, SnapshotDecodeError> {
    if text.len() > SNAPSHOT_TEXT_LENGTH_MAX {
        return Err(SnapshotDecodeError::TooLarge);
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|_| SnapshotDecodeError::Text)?;
    let stored =
        StoredSnapshot::decode(bytes.as_slice()).map_err(|_| SnapshotDecodeError::Message)?;
    if stored.format_version != SNAPSHOT_FORMAT_VERSION {
        return Err(SnapshotDecodeError::FormatVersion {
            found: stored.format_version,
        });
    }
    if stored.wire_contract != wire_contract {
        return Err(SnapshotDecodeError::WireContract);
    }
    Ok(SnapshotEntries(
        stored
            .entries
            .into_iter()
            .map(|entry| (entry.name, entry.message))
            .collect(),
    ))
}

impl FromIterator<(SnapshotEntryName, Vec<u8>)> for SnapshotEntries {
    fn from_iter<I: IntoIterator<Item = (SnapshotEntryName, Vec<u8>)>>(entries: I) -> Self {
        Self(
            entries
                .into_iter()
                .map(|(name, message)| (name.as_str().to_owned(), message))
                .collect(),
        )
    }
}

/// Encodes `entries`, dropping the largest ones until the text fits [`SNAPSHOT_TEXT_LENGTH_MAX`],
/// so the small entries most screens need survive one large list; `None` when none fits.
pub(crate) fn encode_snapshot(
    entries: &SnapshotEntries,
    wire_contract: &str,
    saved_at_unix_ms: i64,
) -> Option<String> {
    let mut entries = entries
        .0
        .iter()
        .map(|(name, message)| StoredEntry {
            name: name.clone(),
            message: message.clone(),
        })
        .collect::<Vec<_>>();
    entries.sort_by_key(|entry| entry.message.len());
    let mut stored = StoredSnapshot {
        format_version: SNAPSHOT_FORMAT_VERSION,
        wire_contract: wire_contract.to_owned(),
        saved_at_unix_ms,
        entries,
    };
    while !stored.entries.is_empty() {
        let encoded_length = stored.encoded_len();
        if base64::encoded_len(encoded_length, true)
            .is_some_and(|length| length <= SNAPSHOT_TEXT_LENGTH_MAX)
        {
            return Some(base64::engine::general_purpose::STANDARD.encode(stored.encode_to_vec()));
        }
        stored.entries.pop();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROFILES: SnapshotEntryName = SnapshotEntryName::new("profiles");
    const AGENTS: SnapshotEntryName = SnapshotEntryName::new("agents");

    #[test]
    fn a_snapshot_round_trips_for_its_wire_contract() {
        let text = encode_snapshot(
            &SnapshotEntries::from_iter([(PROFILES, vec![1, 2, 3]), (AGENTS, Vec::new())]),
            "contract-a",
            42,
        )
        .unwrap();
        let entries = decode_snapshot(&text, "contract-a").unwrap();
        assert_eq!(entries.get(PROFILES), Some([1, 2, 3].as_slice()));
        assert_eq!(entries.get(AGENTS), Some([].as_slice()));
        assert_eq!(
            entries.get(SnapshotEntryName::new("projects")),
            None,
            "an entry the snapshot lacks is a placeholder, not an error"
        );
    }

    #[test]
    fn another_contract_format_or_corrupt_text_is_discarded() {
        let text = encode_snapshot(
            &SnapshotEntries::from_iter([(PROFILES, vec![1])]),
            "contract-a",
            0,
        )
        .unwrap();
        assert_eq!(
            decode_snapshot(&text, "contract-b"),
            Err(SnapshotDecodeError::WireContract)
        );
        let older = StoredSnapshot {
            format_version: 0,
            wire_contract: "contract-a".to_owned(),
            saved_at_unix_ms: 0,
            entries: Vec::new(),
        };
        let older = base64::engine::general_purpose::STANDARD.encode(older.encode_to_vec());
        assert_eq!(
            decode_snapshot(&older, "contract-a"),
            Err(SnapshotDecodeError::FormatVersion { found: 0 })
        );
        assert_eq!(
            decode_snapshot("not base64!", "contract-a"),
            Err(SnapshotDecodeError::Text)
        );
        assert_eq!(
            decode_snapshot("AAAA", "contract-a"),
            Err(SnapshotDecodeError::Message)
        );
        assert_eq!(
            decode_snapshot(&"A".repeat(SNAPSHOT_TEXT_LENGTH_MAX + 4), "contract-a"),
            Err(SnapshotDecodeError::TooLarge)
        );
    }

    #[test]
    fn an_oversized_snapshot_drops_its_largest_entries() {
        let large = vec![7; SNAPSHOT_TEXT_LENGTH_MAX];
        let text = encode_snapshot(
            &SnapshotEntries::from_iter([(AGENTS, large.clone()), (PROFILES, vec![1])]),
            "contract-a",
            0,
        )
        .unwrap();
        assert!(text.len() <= SNAPSHOT_TEXT_LENGTH_MAX);
        let entries = decode_snapshot(&text, "contract-a").unwrap();
        assert_eq!(entries.get(PROFILES), Some([1].as_slice()));
        assert_eq!(entries.get(AGENTS), None);
        assert_eq!(
            encode_snapshot(
                &SnapshotEntries::from_iter([(AGENTS, large)]),
                "contract-a",
                0
            ),
            None
        );
    }
}
