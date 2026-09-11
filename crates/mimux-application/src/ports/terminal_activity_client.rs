use mimux_models::SessionName;
use thiserror::Error;

#[derive(Debug, Eq, PartialEq)]
pub enum TerminalOutputEvent {
    Ready,
    Output,
    Bell,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalPaneInspection {
    pub session_name: SessionName,
    pub foreground_process_name: String,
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
