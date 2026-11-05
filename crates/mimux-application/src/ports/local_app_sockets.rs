use mimux_models::apps::AppSocketPath;
use thiserror::Error;

/// Reaches local apps' Unix sockets without starting anything.
pub trait LocalAppSockets: Send + Sync + 'static {
    /// Connects to the socket, checks that a process of this user serves it, and closes the
    /// connection.
    fn probe(
        &self,
        socket: &AppSocketPath,
    ) -> impl Future<Output = Result<(), AppSocketError>> + Send;
}

/// Why an app's socket took no connection.
#[derive(Debug, Error)]
pub enum AppSocketError {
    #[error("no socket exists at the path")]
    Missing,
    #[error("nothing accepts connections on the socket")]
    Refused,
    #[error("a process of another user, {uid}, serves the socket")]
    ForeignPeer { uid: u32 },
    /// Any other failure, such as a permission error or a connection that timed out.
    #[error(transparent)]
    Unreachable(#[from] std::io::Error),
}

impl AppSocketError {
    /// Whether no app answers at all, so starting it may help, rather than something answering
    /// that mimux must not talk to.
    #[must_use]
    pub const fn is_stopped(&self) -> bool {
        matches!(self, Self::Missing | Self::Refused)
    }
}
