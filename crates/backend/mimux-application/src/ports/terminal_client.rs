use std::{
    io::Read,
    path::PathBuf,
    sync::{Arc, mpsc::Sender},
};

use mimux_models::SessionName;
use thiserror::Error;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalTarget {
    Attach(SessionName),
    LoginShell { cwd: PathBuf },
}

/// The owned byte streams transferred from one terminal session to its bridge.
pub struct TerminalIo {
    reader: Box<dyn Read + Send>,
    input: Sender<Vec<u8>>,
}

impl TerminalIo {
    #[must_use]
    pub fn new(reader: Box<dyn Read + Send>, input: Sender<Vec<u8>>) -> Self {
        Self { reader, input }
    }

    #[must_use]
    pub fn into_parts(self) -> (Box<dyn Read + Send>, Sender<Vec<u8>>) {
        (self.reader, self.input)
    }
}

/// One live terminal child consumed by the server stream bridge.
///
/// Input senders must be dropped before `shutdown`. Shutdown is bounded and always reaps the
/// child.
pub trait TerminalSession: Send {
    fn take_io(&mut self) -> Option<TerminalIo>;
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
