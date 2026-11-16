use mimux_models::{
    SessionName,
    terminal_activity::{TerminalNotification, TerminalPaneId},
};
use thiserror::Error;

/// `Ready` once the observer attaches, then each signal a program sends through its output.
/// Other output produces no event.
#[derive(Debug, Eq, PartialEq)]
pub enum TerminalOutputEvent {
    Ready,
    Bell,
    Notification(TerminalNotification),
    /// A pane set its title; the next inspection reads it.
    TitleSet,
    /// The session's host raised attention it counted itself, for an observer that follows the
    /// host's own Mimux.
    HostAttention,
    /// The session's program reported a status that asks for its owner, such as an agent's
    /// finished turn or permission request.
    ProgramAttention(TerminalNotification),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalPaneInspection {
    pub session_name: SessionName,
    pub pane_id: TerminalPaneId,
    pub foreground_process_name: String,
    /// Whether the session currently shows this pane: the active pane of its active window.
    pub displayed: bool,
    /// The title a program set; empty when none did.
    pub title: String,
}

pub trait TerminalActivityClient: Send + Sync + 'static {
    type Observer: TerminalOutputObserver;

    fn inspect_panes(
        &self,
    ) -> impl Future<Output = Result<Vec<TerminalPaneInspection>, TerminalActivityInspectionError>> + Send;

    fn observe_output(
        &self,
        name: &SessionName,
    ) -> Result<Self::Observer, TerminalActivityInspectionError>;
}

pub trait TerminalOutputObserver: Send + 'static {
    fn next_event(
        &mut self,
    ) -> impl Future<Output = Result<TerminalOutputEvent, TerminalActivityInspectionError>> + Send;
    fn shutdown(self) -> impl Future<Output = ()> + Send;

    /// Whether this observer's events already carry every reason for attention the session
    /// raises, as another host's own Mimux or programs' status reports do, so the worker adds no
    /// long commands or agent hooks' attention of its own.
    fn counts_every_attention(&self) -> bool {
        false
    }
}

/// Another host's own Mimux, which streams its sessions' activity to this machine.
pub trait HostActivityClient: Send + Sync + 'static {
    type Watch: HostActivityWatch;

    /// Starts the host's activity stream, which answers once it reads a subscription.
    ///
    /// # Errors
    ///
    /// Fails when the stream cannot start on this machine.
    fn watch_activity(&self) -> anyhow::Result<Self::Watch>;
}

/// One activity stream from another host's Mimux, carrying length-prefixed activity frames.
pub trait HostActivityWatch: Send + 'static {
    /// Sends an encoded activity client frame.
    fn send(&mut self, frame: Vec<u8>) -> impl Future<Output = anyhow::Result<()>> + Send;
    /// The next encoded server frame, which may be compressed.
    fn next_frame(
        &mut self,
    ) -> impl Future<Output = Result<Vec<u8>, HostActivityWatchError>> + Send;
}

#[derive(Debug, Error)]
pub enum HostActivityWatchError {
    /// The host's Mimux predates activity streams, or the host has none.
    #[error("{0}")]
    Unsupported(String),
    #[error("{0:#}")]
    Ended(anyhow::Error),
}

#[derive(Debug, Error)]
pub enum TerminalActivityInspectionError {
    #[error("terminal activity inspection timed out")]
    Timeout,
    #[error("terminal activity output is invalid or exceeds its bound")]
    InvalidOutput,
    #[error("terminal activity process failed")]
    Process(#[source] std::io::Error),
    #[error("terminal activity command exited unsuccessfully")]
    CommandFailed,
}
