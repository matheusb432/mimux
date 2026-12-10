//! What `mimux-server doctor` prints for `mimux doctor`: one JSON object about the server's
//! build and the configuration as the server reads it.

use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ServerDoctorReport {
    pub hosted_releases: HostedReleases,
    /// A sentence for each problem the server's configuration readers find, which the server
    /// logs at startup before going on without the setting.
    pub configuration_problems: Vec<String>,
}

/// The releases of the modules the server hosts, which their own CLIs' releases must match.
#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HostedReleases {
    pub pwf: String,
    pub gtl: String,
}
