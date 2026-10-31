use std::path::PathBuf;

use mimux_models::{
    RemoteHost,
    agents::{AgentActivityRevision, AgentAnswer, AgentConversationId, AgentInput, AgentTaskId},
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
}

/// The Mimux of other hosts, which answers the agents running there.
pub trait RemoteAgentClient: Send + Sync + 'static {
    fn answer_agent(
        &self,
        host: &RemoteHost,
        conversation: &AgentConversationId,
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
    #[error("{0}")]
    Unreachable(String),
    #[error(transparent)]
    Failed(anyhow::Error),
}

/// One task of the owner's task tracker.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrackedTask {
    pub title: String,
    pub status: String,
    pub body: String,
}

/// The owner's task tracker, which agents' sessions name their tasks from.
pub trait TaskTracker: Send + Sync + 'static {
    /// The task, or `None` when the tracker does not know it.
    fn task(
        &self,
        id: &AgentTaskId,
    ) -> impl Future<Output = anyhow::Result<Option<TrackedTask>>> + Send;

    /// The task's file, or `None` when the tracker does not know it.
    fn task_path(
        &self,
        id: &AgentTaskId,
    ) -> impl Future<Output = anyhow::Result<Option<PathBuf>>> + Send;
}
