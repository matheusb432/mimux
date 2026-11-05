//! Local apps that serve HTTP on their own Unix sockets, which mimux opens in sandboxed frames.

pub mod app_starts;
pub mod get_app_project_paths;
pub mod list_apps;
pub mod mount_app;

use app_starts::AppStartPhase;

use crate::ports::AppSocketError;

/// Whether an app can be opened now.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LocalAppState {
    /// A process of this user accepts connections on the app's socket.
    Ready,
    /// No socket answers: the path is missing or nothing accepts on it.
    Stopped,
    /// Another failure, such as a permission error or another user's process serving the socket.
    Unreachable,
    /// Mimux is running the app's start command.
    Starting,
    /// The last start failed and the socket still does not answer.
    StartFailed,
}

impl LocalAppState {
    /// A socket that answers wins over any start; a running start wins over a silent socket.
    #[must_use]
    pub const fn new(probe: &Result<(), AppSocketError>, start: AppStartPhase) -> Self {
        match (probe, start) {
            (Ok(()), _) => Self::Ready,
            (Err(_), AppStartPhase::Starting) => Self::Starting,
            (Err(error), AppStartPhase::Failed) if error.is_stopped() => Self::StartFailed,
            (Err(error), _) if error.is_stopped() => Self::Stopped,
            (Err(_), _) => Self::Unreachable,
        }
    }
}
