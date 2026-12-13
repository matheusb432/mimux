use mimux_models::{
    RemoteHost, SessionName,
    agents::{
        AgentActivityRevision, AgentAnswer, AgentDialogScreen, AgentInput, AgentResumeCommand,
        AgentThreadKey,
    },
    terminal_activity::TerminalPaneId,
};
use thiserror::Error;

/// The terminals agents run in on this machine.
pub trait AgentInputClient: Send + Sync + 'static {
    /// Types `input` into `pane`.
    fn send_agent_input(
        &self,
        pane: TerminalPaneId,
        input: AgentInput,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// Reads the dialog `pane` shows from its screen.
    fn read_agent_screen(
        &self,
        pane: TerminalPaneId,
    ) -> impl Future<Output = anyhow::Result<AgentDialogScreen>> + Send;

    /// Types `command` and Enter into the shell of `session`'s active pane.
    fn send_resume_command(
        &self,
        session: &SessionName,
        command: &AgentResumeCommand,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
}

/// The Mimux of other hosts, which answers the agents running there.
pub trait RemoteAgentClient: Send + Sync + 'static {
    fn answer_agent(
        &self,
        host: &RemoteHost,
        thread: &AgentThreadKey,
        revision: AgentActivityRevision,
        answer: &AgentAnswer,
    ) -> impl Future<Output = Result<(), RemoteAgentAnswerError>> + Send;
}

/// Why another host's Mimux refused an answer.
#[derive(Debug, Error)]
pub enum RemoteAgentAnswerError {
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Conflict(String),
    /// This answer's keys, or an earlier answer's, were typed into a question dialog that is
    /// still open.
    #[error("{0}")]
    DialogOpen(String),
    /// The agent's terminal shows another dialog than the one answered, so nothing was typed.
    #[error("{0}")]
    DialogNotShown(String),
    #[error("{0}")]
    Unreachable(String),
    #[error(transparent)]
    Failed(anyhow::Error),
}
