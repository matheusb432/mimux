//! Records as the layer carries them: a kind a module registered, a key, a version, a place in
//! the writing box's change sequence, and the value its module encoded, or none for a
//! tombstone.

use std::fmt;

use thiserror::Error;

use crate::{ReplicaSyncRevision, ReplicaVersion};

/// The longest kind name a store holds.
pub const RECORD_KIND_NAME_BYTES_MAX: usize = 64;
/// The longest key a store holds.
pub const RECORD_KEY_BYTES_MAX: usize = 64;

fn is_identifier(text: &str) -> bool {
    text.bytes()
        .next()
        .is_some_and(|byte| byte.is_ascii_lowercase())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum RecordNameError {
    #[error("a module name is lowercase ASCII letters, digits, and `_`, starting with a letter")]
    Module,
    #[error(
        "a record kind is named `<module>.<kind>`, each lowercase ASCII letters, digits, and `_` starting with a letter, in at most {RECORD_KIND_NAME_BYTES_MAX} bytes"
    )]
    Kind,
    #[error("a record key holds at most {RECORD_KEY_BYTES_MAX} bytes")]
    Key,
}

/// A module that replicates records, such as `core` or `tasks`.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ReplicaModuleName(String);

impl ReplicaModuleName {
    pub fn try_new(value: String) -> Result<Self, RecordNameError> {
        if value.len() < RECORD_KIND_NAME_BYTES_MAX && is_identifier(&value) {
            Ok(Self(value))
        } else {
            Err(RecordNameError::Module)
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ReplicaModuleName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// A kind of record, named `<module>.<kind>` by the module that registers it.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct RecordKindName(String);

impl RecordKindName {
    pub fn try_new(value: String) -> Result<Self, RecordNameError> {
        let valid = value.len() <= RECORD_KIND_NAME_BYTES_MAX
            && value
                .split_once('.')
                .is_some_and(|(module, kind)| is_identifier(module) && is_identifier(kind));
        if valid {
            Ok(Self(value))
        } else {
            Err(RecordNameError::Kind)
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The module that registers the kind.
    #[must_use]
    pub fn module(&self) -> &str {
        self.0
            .split_once('.')
            .map_or(&*self.0, |(module, _)| module)
    }

    /// Whether `module` registers the kind.
    #[must_use]
    pub fn belongs_to(&self, module: &ReplicaModuleName) -> bool {
        self.module() == module.as_str()
    }
}

impl fmt::Display for RecordKindName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// What tells a kind's records apart; a kind with one record uses the empty key.
#[derive(Clone, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct RecordKey(String);

impl RecordKey {
    pub fn try_new(value: String) -> Result<Self, RecordNameError> {
        if value.len() <= RECORD_KEY_BYTES_MAX {
            Ok(Self(value))
        } else {
            Err(RecordNameError::Key)
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A record's kind and key: the identity every box gives it.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct RecordName {
    pub kind: RecordKindName,
    pub key: RecordKey,
}

impl RecordName {
    pub fn try_from_parts(kind: String, key: String) -> Result<Self, RecordNameError> {
        Ok(Self {
            kind: RecordKindName::try_new(kind)?,
            key: RecordKey::try_new(key)?,
        })
    }
}

impl fmt::Display for RecordName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.key.as_str() {
            "" => write!(formatter, "{}", self.kind),
            key => write!(formatter, "{} {key}", self.kind),
        }
    }
}

/// A record's value as its module encodes it.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct EncodedRecordValue(Vec<u8>);

impl EncodedRecordValue {
    #[must_use]
    pub const fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}

/// One version of a record, or its tombstone when it has no value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecordEnvelope {
    pub name: RecordName,
    pub version: ReplicaVersion,
    pub sync_rev: ReplicaSyncRevision,
    pub value: Option<EncodedRecordValue>,
}

/// Records in change order, and the revision a cursor reaches once it holds them, which may run
/// past the last record when later changes touched records the page left out.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecordPage {
    records: Vec<RecordEnvelope>,
    through: ReplicaSyncRevision,
}

impl RecordPage {
    pub fn try_new(
        records: Vec<RecordEnvelope>,
        through: ReplicaSyncRevision,
    ) -> Result<Self, RecordPageError> {
        if records
            .windows(2)
            .any(|pair| pair[0].sync_rev >= pair[1].sync_rev)
        {
            return Err(RecordPageError::Unordered);
        }
        if records.last().is_some_and(|last| last.sync_rev > through) {
            return Err(RecordPageError::ThroughBeforeRecords);
        }
        Ok(Self { records, through })
    }

    #[must_use]
    pub fn records(&self) -> &[RecordEnvelope] {
        &self.records
    }

    #[must_use]
    pub const fn through(&self) -> ReplicaSyncRevision {
        self.through
    }

    #[must_use]
    pub fn into_records(self) -> Vec<RecordEnvelope> {
        self.records
    }
}

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum RecordPageError {
    #[error("records are not in change order")]
    Unordered,
    #[error("a page runs through a revision before its records")]
    ThroughBeforeRecords,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MachineName, ReplicaHlc};

    #[test]
    fn kinds_are_named_by_their_module() {
        let kind = RecordKindName::try_new("core.profile_order".to_owned()).unwrap();
        assert_eq!(kind.module(), "core");
        assert!(kind.belongs_to(&ReplicaModuleName::try_new("core".to_owned()).unwrap()));
        assert!(!kind.belongs_to(&ReplicaModuleName::try_new("tasks".to_owned()).unwrap()));
        for invalid in [
            "profile",
            "core.",
            ".profile",
            "Core.profile",
            "core.profile.order",
            "core.9profile",
            "core.pro-file",
        ] {
            assert_eq!(
                RecordKindName::try_new(invalid.to_owned()),
                Err(RecordNameError::Kind),
                "{invalid}"
            );
        }
        let long = format!("core.{}", "k".repeat(RECORD_KIND_NAME_BYTES_MAX - 4));
        assert_eq!(RecordKindName::try_new(long), Err(RecordNameError::Kind));
    }

    #[test]
    fn keys_bound_their_length_and_singletons_use_the_empty_key() {
        assert!(RecordKey::try_new(String::new()).is_ok());
        assert!(RecordKey::try_new("k".repeat(RECORD_KEY_BYTES_MAX)).is_ok());
        assert_eq!(
            RecordKey::try_new("k".repeat(RECORD_KEY_BYTES_MAX + 1)),
            Err(RecordNameError::Key)
        );
        let singleton =
            RecordName::try_from_parts("core.profile_order".to_owned(), String::new()).unwrap();
        assert_eq!(singleton.to_string(), "core.profile_order");
    }

    #[test]
    fn pages_hold_records_in_change_order_through_their_last() {
        let record = |sync_rev| RecordEnvelope {
            name: RecordName::try_from_parts("core.profile".to_owned(), "a".to_owned()).unwrap(),
            version: ReplicaVersion {
                hlc: ReplicaHlc::new(1),
                machine: MachineName::try_new("tower".to_owned()).unwrap(),
            },
            sync_rev: ReplicaSyncRevision::new(sync_rev),
            value: None,
        };
        let through = ReplicaSyncRevision::new(9);
        assert!(RecordPage::try_new(vec![record(1), record(3)], through).is_ok());
        assert_eq!(
            RecordPage::try_new(vec![record(3), record(3)], through),
            Err(RecordPageError::Unordered)
        );
        assert_eq!(
            RecordPage::try_new(vec![record(10)], through),
            Err(RecordPageError::ThroughBeforeRecords)
        );
    }
}
