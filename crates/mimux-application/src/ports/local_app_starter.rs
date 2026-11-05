use mimux_models::apps::{AppId, AppSocketPath, AppStartCommand};
use thiserror::Error;

/// Runs local apps' start commands.
pub trait LocalAppStarter: Send + Sync + 'static {
    /// Runs the app's start command, then waits for its socket to accept a connection, each
    /// within its own bound.
    fn start(
        &self,
        app: &AppId,
        command: &AppStartCommand,
        socket: &AppSocketPath,
    ) -> impl Future<Output = Result<(), AppStartError>> + Send;
}

/// The start command could not run, exited unsuccessfully, ran too long, or left the socket
/// silent.
#[derive(Debug, Error)]
#[error("{0:#}")]
pub struct AppStartError(pub anyhow::Error);
