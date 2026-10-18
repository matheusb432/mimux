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
