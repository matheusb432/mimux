//! User-private local IPC between mimux-server and the clients of the modules it hosts. A port
//! names one server instance, and each instance's endpoint follows its port.

pub mod instance;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

use std::path::PathBuf;

pub use mimux_models::connections::ConfiguredServerPort;
#[cfg(unix)]
pub use unix::{LocalEndpoint, listener::LocalListener};
#[cfg(windows)]
pub use windows::{LocalEndpoint, LocalListener};

/// Names the directory, or on Windows the pipe namespace, that holds every instance's local
/// endpoint in place of the platform's runtime directory.
pub const RUNTIME_DIRECTORY_VARIABLE: &str = "MIMUX_RUNTIME_DIR";

#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("no mimux server on port {port}: {} does not exist", path.display())]
    NoServerOnPort {
        port: ConfiguredServerPort,
        path: PathBuf,
    },
    #[error("no mimux server at {}: it does not exist", path.display())]
    NoServerAt { path: PathBuf },
    #[error("cannot access mimux-server's local socket")]
    LocalEndpoint(#[from] std::io::Error),
    #[error("could not connect to mimux-server on its local socket")]
    Transport(#[from] tonic::transport::Error),
}
