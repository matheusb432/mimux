//! The session window's task picker's saved state, kept as JSON in its port's `gui/<port>/`
//! directory.

use serde::{Deserialize, Serialize};

/// Unknown fields are ignored, so an older window still reads what a newer one saved.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedTaskPicker {
    /// The options of the last dispatch, which the picker starts from.
    pub last_dispatch: SavedTaskPickerChoices,
    /// The model field's values, most recent first.
    pub model_recents: Vec<String>,
    /// The prompt field's values, most recent first.
    pub prompt_recents: Vec<String>,
}

/// `pwf session` options, as its flags spell them; an absent option leaves pwf's default.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedTaskPickerChoices {
    /// Snippet IDs, in pwf's order.
    pub snippets: Vec<String>,
    /// Such as `claude` or `claude:work`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}
