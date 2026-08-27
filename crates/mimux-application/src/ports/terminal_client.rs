use std::{
    io::Read,
    sync::{Arc, mpsc::Sender},
};

use mimux_models::SessionName;
use thiserror::Error;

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
    fn shutdown(self: Box<Self>);
}

pub trait TerminalClient: Send + Sync + 'static {
    /// Reports whether the exact multiplexer session exists.
    ///
    /// # Errors
    ///
    /// Returns an error when multiplexer session discovery cannot complete reliably.
    fn session_exists(&self, name: &SessionName) -> Result<bool, TerminalClientError>;

    /// Attaches a terminal to an existing multiplexer session.
    ///
    /// # Errors
    ///
    /// Returns an error when the terminal process cannot start.
    fn open(&self, name: &SessionName) -> Result<Box<dyn TerminalSession>, TerminalClientError>;
}

impl<T: TerminalClient + ?Sized> TerminalClient for Arc<T> {
    fn session_exists(&self, name: &SessionName) -> Result<bool, TerminalClientError> {
        (**self).session_exists(name)
    }

    fn open(&self, name: &SessionName) -> Result<Box<dyn TerminalSession>, TerminalClientError> {
        (**self).open(name)
    }
}

#[derive(Debug, Error)]
pub enum TerminalClientError {
    #[error("failed to inspect multiplexer session: {message}")]
    InspectSession { message: String },
    #[error("failed to attach multiplexer session: {message}")]
    AttachSession { message: String },
}
