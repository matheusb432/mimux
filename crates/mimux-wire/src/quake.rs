//! The quake window's saved state, kept as JSON in its port's `gui/<port>/` directory.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SavedQuake {
    /// The profile whose projects the quake's session picker lists first.
    pub profile: Option<i64>,
    /// The quake's sessions in order, each as `name`, or `host:name` on another host.
    pub sessions: Vec<String>,
}
