//! Native user-service management for installed Mimux processes.

use thiserror::Error;

pub mod account;

#[cfg_attr(target_os = "linux", path = "platform/linux.rs")]
#[cfg_attr(target_os = "macos", path = "platform/macos.rs")]
#[cfg_attr(target_os = "windows", path = "platform/windows.rs")]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos", target_os = "windows")),
    path = "platform/unsupported.rs"
)]
mod platform;

#[cfg(any(test, target_os = "macos"))]
mod launchd;

pub use platform::MimuxService;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ServiceStatus {
    NotInstalled,
    Running,
    Stopped,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("service setup is supported on Linux, macOS, and Windows only")]
    UnsupportedPlatform,
    #[error("the Mimux user service is not registered; run `mimux setup` first")]
    NotInstalled,
    /// This machine has no service manager that runs user services, so no Mimux service can be
    /// registered on it.
    #[error("found no service manager for user services: {source}")]
    NoServiceManager {
        #[source]
        source: std::io::Error,
    },
    /// systemd's user manager did not answer, as outside the user's login session.
    #[error("systemd's user manager could not be reached: {diagnostic}")]
    UserManagerUnreachable { diagnostic: String },
    #[error("{action} failed: {source}")]
    Native {
        action: &'static str,
        #[source]
        source: std::io::Error,
    },
    #[error("reloading the user service manager failed: {diagnostic}")]
    ReloadFailed { diagnostic: String },
    #[error("{action} failed: {diagnostic}")]
    Platform {
        action: &'static str,
        diagnostic: String,
    },
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn command_diagnostic(output: &std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.trim().is_empty() {
        return stderr.trim().to_owned();
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !stdout.trim().is_empty() {
        return stdout.trim().to_owned();
    }
    format!("process exited with {}", output.status)
}
