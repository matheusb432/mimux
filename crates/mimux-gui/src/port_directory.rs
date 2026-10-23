//! Where the windows of one server port keep their files.

use std::path::{Path, PathBuf};

use mimux_models::connections::ConfiguredServerPort;

/// `gui/<port>/` beside the Mimux configuration, holding the port's window logs and desktop
/// settings.
#[must_use]
pub fn path(configuration: &Path, port: ConfiguredServerPort) -> PathBuf {
    configuration
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("gui")
        .join(port.to_string())
}
