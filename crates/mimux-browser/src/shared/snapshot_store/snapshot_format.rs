//! The stored text of a snapshot: named protobuf messages, each with when it was saved, behind a
//! format version and the wire contract that encoded them, in Base64 so browser storage keeps it
//! as plain text.

use std::collections::BTreeMap;

use base64::Engine as _;
use prost::Message as _;

/// Changes when the envelope below changes incompatibly; an older or newer snapshot is discarded.
/// Fields added beside the others keep it, since older snapshots decode without them.
const SNAPSHOT_FORMAT_VERSION: u32 = 1;
/// Bounds one computer's snapshot in browser storage, whose quota every key of the origin shares.
pub(crate) const SNAPSHOT_TEXT_LENGTH_MAX: usize = 512 * 1024;

#[derive(Clone, PartialEq, prost::Message)]
struct StoredSnapshot {
    #[prost(uint32, tag = "1")]
    format_version: u32,
    #[prost(string, tag = "2")]
    wire_contract: String,
    /// When the snapshot was written, which dates the entries of a snapshot written before entries
    /// carried their own time.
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
    /// When the message was the current value of what it saves; zero in older snapshots.
    #[prost(int64, tag = "3")]
    saved_at_unix_ms: i64,
}

/// When a snapshot entry's message was the current value of what it saves, as this device's clock
/// read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct SnapshotSavedAt(i64);

impl SnapshotSavedAt {
    /// The time `unix_ms` milliseconds after the Unix epoch, or `None` for the epoch or before,
    /// which no saved entry carries.
    pub(crate) const fn from_unix_ms(unix_ms: i64) -> Option<Self> {
        if unix_ms > 0 {
            Some(Self(unix_ms))
        } else {
            None
        }
    }

    pub(crate) const fn unix_ms(self) -> i64 {
        self.0
    }
}

/// One entry of a decoded snapshot: its encoded message and when it was saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SnapshotEntry {
    pub(crate) message: Vec<u8>,
    pub(crate) saved_at: SnapshotSavedAt,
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

/// The entries of a decoded snapshot, by entry name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SnapshotEntries(BTreeMap<String, SnapshotEntry>);

impl SnapshotEntries {
    pub(crate) fn get(&self, name: SnapshotEntryName) -> Option<&SnapshotEntry> {
        self.0.get(name.as_str())
    }

    pub(crate) fn contains(&self, name: SnapshotEntryName) -> bool {
        self.0.contains_key(name.as_str())
    }

    pub(crate) fn insert(&mut self, name: SnapshotEntryName, entry: SnapshotEntry) {
        self.0.insert(name.as_str().to_owned(), entry);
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
    #[error("the snapshot's entry {name:?} has no time it was saved")]
    Undated { name: String },
}

/// Reads stored `text` written for `wire_contract`, rejecting any other format or contract, since
/// its messages may not decode the same way. An entry without its own time takes the snapshot's,
/// and a snapshot with an entry neither dates is rejected.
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
    let snapshot_saved_at = SnapshotSavedAt::from_unix_ms(stored.saved_at_unix_ms);
    stored
        .entries
        .into_iter()
        .map(|entry| {
            let Some(saved_at) =
                SnapshotSavedAt::from_unix_ms(entry.saved_at_unix_ms).or(snapshot_saved_at)
            else {
                return Err(SnapshotDecodeError::Undated { name: entry.name });
            };
            Ok((
                entry.name,
                SnapshotEntry {
                    message: entry.message,
                    saved_at,
                },
            ))
        })
        .collect::<Result<_, _>>()
        .map(SnapshotEntries)
}

impl FromIterator<(SnapshotEntryName, SnapshotEntry)> for SnapshotEntries {
    fn from_iter<I: IntoIterator<Item = (SnapshotEntryName, SnapshotEntry)>>(entries: I) -> Self {
        Self(
            entries
                .into_iter()
                .map(|(name, entry)| (name.as_str().to_owned(), entry))
                .collect(),
        )
    }
}

/// Encodes `entries` as written at `written_at`, dropping the largest ones until the text fits
/// [`SNAPSHOT_TEXT_LENGTH_MAX`], so the small entries most screens need survive one large list;
/// `None` when none fits.
pub(crate) fn encode_snapshot(
    entries: &SnapshotEntries,
    wire_contract: &str,
    written_at: SnapshotSavedAt,
) -> Option<String> {
    let mut entries = entries
        .0
        .iter()
        .map(|(name, entry)| StoredEntry {
            name: name.clone(),
            message: entry.message.clone(),
            saved_at_unix_ms: entry.saved_at.unix_ms(),
        })
        .collect::<Vec<_>>();
    entries.sort_by_key(|entry| entry.message.len());
    let mut stored = StoredSnapshot {
        format_version: SNAPSHOT_FORMAT_VERSION,
        wire_contract: wire_contract.to_owned(),
        saved_at_unix_ms: written_at.unix_ms(),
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

    fn saved_at(unix_ms: i64) -> SnapshotSavedAt {
        SnapshotSavedAt::from_unix_ms(unix_ms).unwrap()
    }

    fn entry(message: Vec<u8>, unix_ms: i64) -> SnapshotEntry {
        SnapshotEntry {
            message,
            saved_at: saved_at(unix_ms),
        }
    }

    fn stored_text(stored: &StoredSnapshot) -> String {
        base64::engine::general_purpose::STANDARD.encode(stored.encode_to_vec())
    }

    #[test]
    fn a_snapshot_round_trips_each_entry_with_its_saved_time_for_its_wire_contract() {
        let text = encode_snapshot(
            &SnapshotEntries::from_iter([
                (PROFILES, entry(vec![1, 2, 3], 1_000)),
                (AGENTS, entry(Vec::new(), 2_000)),
            ]),
            "contract-a",
            saved_at(3_000),
        )
        .unwrap();
        let entries = decode_snapshot(&text, "contract-a").unwrap();
        assert_eq!(entries.get(PROFILES), Some(&entry(vec![1, 2, 3], 1_000)));
        assert_eq!(entries.get(AGENTS), Some(&entry(Vec::new(), 2_000)));
        assert_eq!(
            entries.get(SnapshotEntryName::new("projects")),
            None,
            "an entry the snapshot lacks is a placeholder, not an error"
        );
    }

    #[test]
    fn an_entry_saved_before_entries_carried_their_time_takes_the_snapshots() {
        let stored = StoredSnapshot {
            format_version: SNAPSHOT_FORMAT_VERSION,
            wire_contract: "contract-a".to_owned(),
            saved_at_unix_ms: 5_000,
            entries: vec![StoredEntry {
                name: PROFILES.as_str().to_owned(),
                message: vec![1],
                saved_at_unix_ms: 0,
            }],
        };
        let entries = decode_snapshot(&stored_text(&stored), "contract-a").unwrap();
        assert_eq!(entries.get(PROFILES), Some(&entry(vec![1], 5_000)));

        let undated = StoredSnapshot {
            saved_at_unix_ms: 0,
            ..stored
        };
        assert_eq!(
            decode_snapshot(&stored_text(&undated), "contract-a"),
            Err(SnapshotDecodeError::Undated {
                name: PROFILES.as_str().to_owned()
            })
        );
    }

    #[test]
    fn another_contract_format_or_corrupt_text_is_discarded() {
        let text = encode_snapshot(
            &SnapshotEntries::from_iter([(PROFILES, entry(vec![1], 1))]),
            "contract-a",
            saved_at(1),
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
        assert_eq!(
            decode_snapshot(&stored_text(&older), "contract-a"),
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
            &SnapshotEntries::from_iter([
                (AGENTS, entry(large.clone(), 1)),
                (PROFILES, entry(vec![1], 1)),
            ]),
            "contract-a",
            saved_at(1),
        )
        .unwrap();
        assert!(text.len() <= SNAPSHOT_TEXT_LENGTH_MAX);
        let entries = decode_snapshot(&text, "contract-a").unwrap();
        assert_eq!(entries.get(PROFILES), Some(&entry(vec![1], 1)));
        assert_eq!(entries.get(AGENTS), None);
        assert_eq!(
            encode_snapshot(
                &SnapshotEntries::from_iter([(AGENTS, entry(large, 1))]),
                "contract-a",
                saved_at(1)
            ),
            None
        );
    }
}
