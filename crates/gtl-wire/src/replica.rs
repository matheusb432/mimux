//! The git module's replicated records as the replica layer carries them: each kind's value as
//! JSON.

use serde::{Deserialize, Serialize};

/// A git project's settings, keyed by its project ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSettingsRecordValue {
    pub comparison_branch: String,
    pub favorite: bool,
    pub excluded_from_push_all: bool,
    /// The project's tag patterns as the settings table stores them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag_patterns: Option<serde_json::Value>,
}

/// Encodes a record's value.
///
/// # Errors
///
/// Fails when the value cannot serialize.
pub fn encode_record_value<V: Serialize>(value: &V) -> Result<Vec<u8>, serde_json::Error> {
    serde_json::to_vec(value)
}

/// Decodes a record's value.
///
/// # Errors
///
/// Fails when the bytes do not hold the kind's value.
pub fn decode_record_value<V: for<'de> Deserialize<'de>>(
    bytes: &[u8],
) -> Result<V, serde_json::Error> {
    serde_json::from_slice(bytes)
}
