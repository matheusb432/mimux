//! User-private local IPC between mimux-server and the clients of the modules it hosts.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub use unix::{LocalEndpoint, listener::LocalListener};
#[cfg(windows)]
pub use windows::{LocalEndpoint, LocalListener};

/// Names the directory, or on Windows the pipe namespace, that holds mimux-server's local socket
/// in place of the platform's runtime directory.
pub const RUNTIME_DIRECTORY_VARIABLE: &str = "MIMUX_RUNTIME_DIR";

#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("cannot access mimux-server's local socket")]
    LocalEndpoint(#[from] std::io::Error),
    #[error("could not connect to mimux-server on its local socket")]
    Transport(#[from] tonic::transport::Error),
}
