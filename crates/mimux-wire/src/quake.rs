//! The quake window's saved state, kept as JSON in its port's `gui/<port>/` directory.

use serde::{Deserialize, Serialize};

/// Unknown fields are ignored, so an older quake still reads what a newer one saved.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedQuake {
    /// The profile whose projects the quake's session picker lists first.
    pub profile: Option<i64>,
    /// The quake's sessions in order, each as `name`, or `host:name` on another host.
    pub sessions: Vec<String>,
    /// The session the quake showed last, as its key in `sessions`.
    pub shown: Option<String>,
    /// The scratch session the quake started on this machine for each startup project.
    pub startup_sessions: Vec<SavedQuakeStartupSession>,
}

/// A startup project and the scratch session the quake started for it on this machine.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SavedQuakeStartupSession {
    /// The project's ID.
    pub project: String,
    /// The session's name.
    pub session: String,
}

/// The sizes the user resized the quake to, per monitor, kept as JSON in its port's
/// `gui/<port>/quake-sizes.json`, least recently resized first.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedQuakeSizes {
    pub monitors: Vec<SavedQuakeSize>,
}

/// One monitor's remembered size, in thousandths of its work area.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SavedQuakeSize {
    /// The monitor's connector, such as `DP-1`.
    pub connector: String,
    pub width_permille: u16,
    pub height_permille: u16,
}
