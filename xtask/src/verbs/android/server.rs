//! The server binary the `android` recipes run for what this box's Mimux configuration and data
//! hold.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context as _, Result, bail};

/// Names the server binary to run, as `just update` does with the one it built; without it the
/// checkout's server is built first.
const SERVER_EXECUTABLE_VARIABLE: &str = "MIMUX_SERVER_EXE";

/// The server binary that `SERVER_EXECUTABLE_VARIABLE` names, or the checkout's, built here into
/// the target directory `just update` builds into.
pub(super) fn executable(root: &Path) -> Result<PathBuf> {
    if let Some(path) = std::env::var_os(SERVER_EXECUTABLE_VARIABLE) {
        return Ok(PathBuf::from(path));
    }
    let status = Command::new("cargo")
        .args([
            "build",
            "--release",
            "--locked",
            "--target-dir",
            "target/install",
            "-p",
            "mimux",
            "--bin",
            "mimux-server",
        ])
        .current_dir(root)
        .status()
        .context("cargo could not start")?;
    if !status.success() {
        bail!("building mimux-server failed");
    }
    Ok(root.join("target/install/release/mimux-server"))
}
