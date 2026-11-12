//! Where the windows of one server port keep their files.

use std::path::{Path, PathBuf};

use mimux_models::{connections::ConfiguredServerPort, ghostty::DesktopWindow};

/// `gui/<port>/` beside the Mimux configuration, holding the port's window logs, the
/// [state files](crate::port_state_file) its windows remember themselves in, and its appearance
/// configuration.
#[must_use]
pub fn path(configuration: &Path, port: ConfiguredServerPort) -> PathBuf {
    configuration
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("gui")
        .join(port.to_string())
}

/// The Ghostty configuration holding the appearance choices for `window`, which that window of
/// the port loads after the user's own.
#[must_use]
pub fn appearance_config_path(
    configuration: &Path,
    port: ConfiguredServerPort,
    window: DesktopWindow,
) -> PathBuf {
    path(configuration, port).join(appearance_config_name(window))
}

/// The name of [`appearance_config_path`] within the port's directory.
#[must_use]
pub const fn appearance_config_name(window: DesktopWindow) -> &'static str {
    match window {
        DesktopWindow::Main => "appearance-main.ghostty",
        DesktopWindow::Quake => "appearance-quake.ghostty",
        DesktopWindow::Ask => "appearance-ask.ghostty",
    }
}
