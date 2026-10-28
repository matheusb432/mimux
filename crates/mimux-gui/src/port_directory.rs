//! Where the windows of one server port keep their files.

use std::path::{Path, PathBuf};

use mimux_models::connections::ConfiguredServerPort;

/// `gui/<port>/` beside the Mimux configuration, holding the port's window logs, desktop
/// settings, and appearance configuration.
#[must_use]
pub fn path(configuration: &Path, port: ConfiguredServerPort) -> PathBuf {
    configuration
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("gui")
        .join(port.to_string())
}

/// The Ghostty configuration holding the appearance choices, which every window of the port loads
/// after the user's own.
#[must_use]
pub fn appearance_config_path(configuration: &Path, port: ConfiguredServerPort) -> PathBuf {
    path(configuration, port).join("appearance.ghostty")
}
