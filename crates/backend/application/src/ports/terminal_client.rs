use std::{
    io::Read,
    path::PathBuf,
    sync::{Arc, mpsc::Sender},
};

use models::SessionName;
use thiserror::Error;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalTarget {
    Attach(SessionName),
    LoginShell { cwd: PathBuf },
}

/// One live terminal child consumed by the server stream bridge.
///
/// Input senders must be dropped before `shutdown`. Shutdown is bounded and always reaps the
/// child.
pub trait TerminalSession: Send {
    fn take_reader(&mut self) -> Option<Box<dyn Read + Send>>;
    fn input(&self) -> Sender<Vec<u8>>;
    fn resize(&self, cols: u16, rows: u16);
    fn child_pid(&self) -> Option<u32>;
    fn shutdown(self: Box<Self>);
}

pub trait TerminalClient: Send + Sync + 'static {
    fn live_sessions(&self) -> Vec<SessionName>;

    /// Opens the selected terminal target.
    ///
    /// # Errors
    ///
    /// Returns an error when the terminal process cannot start.
    fn open(
        &self,
        target: &TerminalTarget,
    ) -> Result<Box<dyn TerminalSession>, TerminalClientError>;
}

impl<T: TerminalClient + ?Sized> TerminalClient for Arc<T> {
    fn live_sessions(&self) -> Vec<SessionName> {
        (**self).live_sessions()
    }

    fn open(
        &self,
        target: &TerminalTarget,
    ) -> Result<Box<dyn TerminalSession>, TerminalClientError> {
        (**self).open(target)
    }
}

#[derive(Debug, Error)]
pub enum TerminalClientError {
    #[error("failed to open terminal: {message}")]
    Open { message: String },
}
