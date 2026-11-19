//! The tasks module's replicated records as the replica layer carries them: each kind's value as
//! JSON. Paths below the home directory travel in the `~/` form, so each box resolves them
//! against its own home.

use serde::{Deserialize, Serialize};

/// The tasks module's settings for a project: its task location and Obsidian vault. Its title,
/// directory, and pause are the project catalogue's, which replicates them as core's records; its
/// snapshot setting, landing, and task-number counter are records of their own, so a change to one
/// never carries another box's copy of the rest. A value a box on an older release wrote also
/// carries the project's title, source, and creation time, which this value ignores.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSettingsRecordValue {
    pub tasks_kind: String,
    pub tasks_path: String,
    pub obsidian_vault: Option<String>,
}

/// A landing that is on; off is the record's absence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectLandingRecordValue {
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskGroupRecordValue {
    pub parent: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskGroupMemberRecordValue {
    pub group: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskFoldChoiceRecordValue {
    pub followup: bool,
}

/// Encodes a record's value.
///
/// # Errors
///
/// Fails only when the value cannot become JSON, which these values always can.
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
