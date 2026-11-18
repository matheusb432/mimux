//! The session window's saved state, kept as JSON in its port's `gui/<port>/` directory.

use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::Value;

/// The session window's state, kept as `window.json`. Unknown fields are ignored, so an older
/// window still reads what a newer one saved, and a field holding a value of another type keeps
/// its default alone, so the pinned sessions outlive a bad width or flag.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedSessionWindow {
    #[serde(deserialize_with = "default_on_wrong_type")]
    pub agents_panel_open: bool,
    /// The Agents sidebar's width in logical pixels; absent until the sidebar was first shown.
    #[serde(deserialize_with = "default_on_wrong_type")]
    pub agents_panel_width: Option<u32>,
    /// The sessions pinned to the sidebar's top, earliest first, each as `name`, or `host:name`
    /// on another host; an entry that is not a string is skipped.
    #[serde(deserialize_with = "strings_skipping_others")]
    pub pinned_agent_sessions: Vec<String>,
    /// Whether the sidebar's Closed list shows its rows.
    #[serde(deserialize_with = "default_on_wrong_type")]
    pub agents_closed_open: bool,
    /// Whether the sidebar's Branches zone is folded; it starts open.
    #[serde(deserialize_with = "default_on_wrong_type")]
    pub agents_branches_folded: bool,
}

fn default_on_wrong_type<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    let value = Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

fn strings_skipping_others<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let entries: Vec<Value> = default_on_wrong_type(deserializer)?;
    Ok(entries
        .into_iter()
        .filter_map(|entry| match entry {
            Value::String(text) => Some(text),
            _ => None,
        })
        .collect())
}
