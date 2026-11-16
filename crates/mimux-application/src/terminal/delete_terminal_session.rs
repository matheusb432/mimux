use std::sync::Arc;

use mimux_models::{
    MachineName, SessionName,
    agents::{AgentThreadKey, AgentThreadVersion},
};
use thiserror::Error;

use crate::ports::{TerminalClient, TerminalClientError};

#[derive(Debug)]
pub struct DeleteTerminalSession {
    pub session_name: SessionName,
}

#[derive(Debug)]
pub struct DeletedTerminalSession {
    /// Why closing the agent threads the session finished failed, which leaves them awaiting
    /// review.
    pub agent_threads_close_error: Option<anyhow::Error>,
}

#[derive(Debug, Error)]
pub enum DeleteTerminalSessionError {
    #[error("terminal session not found")]
    NotFound,
    #[error("deleting terminal session")]
    Terminal(#[source] TerminalClientError),
    #[error("terminal deletion worker failed")]
    Worker(#[source] tokio::task::JoinError),
    #[error("closing the deleted terminal's saved tab")]
    Persistence(#[source] sqlx::Error),
}

/// This machine's agent threads, as far as deleting a session needs.
pub trait SessionAgentThreads: Send + Sync + 'static {
    /// The live threads in `session` that nothing runs for, with the versions held now.
    fn idle_threads(&self, session: &SessionName) -> Vec<(AgentThreadKey, AgentThreadVersion)>;

    /// Closes each thread with this host's review of the version given, which still covers the
    /// thread once the session's end ends it, but not new activity since.
    fn close_threads(
        &self,
        threads: Vec<(AgentThreadKey, AgentThreadVersion)>,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
}

/// Kills a session of this machine and closes its saved tabs, then closes the agent threads that
/// had finished in it, at the versions they held before the kill. Threads still working, and
/// threads that ended earlier, stay for the owner to review.
#[cqrsy::command]
pub async fn execute(
    command: DeleteTerminalSession,
    terminal: Arc<dyn TerminalClient>,
    database: &sqlx::SqlitePool,
    local_machine: &MachineName,
    agents: &impl SessionAgentThreads,
) -> Result<DeletedTerminalSession, DeleteTerminalSessionError> {
    let finished = agents.idle_threads(&command.session_name);
    let session_name = command.session_name.clone();
    let deleted = tokio::task::spawn_blocking(move || terminal.delete(&session_name))
        .await
        .map_err(DeleteTerminalSessionError::Worker)?
        .map_err(DeleteTerminalSessionError::Terminal)?;
    let closed =
        sqlx::query("DELETE FROM project_terminal_tab WHERE host = ?1 AND session_name = ?2")
            .bind(local_machine.as_ref())
            .bind(command.session_name.as_ref())
            .execute(database)
            .await
            .map_err(DeleteTerminalSessionError::Persistence)?
            .rows_affected();
    if !deleted && closed == 0 {
        return Err(DeleteTerminalSessionError::NotFound);
    }
    let agent_threads_close_error = if deleted && !finished.is_empty() {
        agents.close_threads(finished).await.err()
    } else {
        None
    };
    Ok(DeletedTerminalSession {
        agent_threads_close_error,
    })
}
