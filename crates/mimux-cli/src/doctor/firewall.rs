//! Whether this machine's firewall lets phones reach the WebTransport UDP port: on Windows and
//! macOS the firewall that asks about each new server executable, and on Linux ufw. Each platform's
//! decision is a plain function over what its tools print, compiled for tests on every platform.

#[cfg(any(test, target_os = "linux"))]
mod linux;
#[cfg(any(test, target_os = "macos"))]
mod macos;
#[cfg(any(test, target_os = "windows"))]
mod windows;

use std::path::Path;

use mimux_models::connections::ConfiguredServerPort;

use super::report::Check;

/// `server` is the `mimux-server` executable the service runs, when it is known.
#[cfg_attr(
    not(any(target_os = "macos", target_os = "windows")),
    expect(
        unused_variables,
        reason = "only the macOS and Windows firewalls hold rules per program"
    )
)]
pub(super) fn check(port: ConfiguredServerPort, server: Option<&Path>) -> Check {
    #[cfg(target_os = "linux")]
    return linux::check(port);
    #[cfg(target_os = "windows")]
    return windows::check(port, server);
    #[cfg(target_os = "macos")]
    return macos::check(port, server);
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    return Check::skip(
        super::report::CheckId::Firewall,
        format!("This check knows no firewall of this platform; it has to let UDP port {port} in."),
    );
}
