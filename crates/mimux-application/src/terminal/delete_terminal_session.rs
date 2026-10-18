use std::sync::Arc;

use mimux_models::SessionName;
use thiserror::Error;

use crate::ports::{TerminalClient, TerminalClientError};

#[derive(Debug)]
pub struct DeleteTerminalSession {
    pub session_name: SessionName,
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

#[cqrsy::command]
pub async fn execute(
    command: DeleteTerminalSession,
    terminal: Arc<dyn TerminalClient>,
    database: &sqlx::SqlitePool,
) -> Result<(), DeleteTerminalSessionError> {
    let session_name = command.session_name.clone();
    let deleted = tokio::task::spawn_blocking(move || terminal.delete(&session_name))
        .await
        .map_err(DeleteTerminalSessionError::Worker)?
        .map_err(DeleteTerminalSessionError::Terminal)?;
    let closed =
        sqlx::query("DELETE FROM project_terminal_tab WHERE host IS NULL AND session_name = ?1")
            .bind(command.session_name.as_ref())
            .execute(database)
            .await
            .map_err(DeleteTerminalSessionError::Persistence)?
            .rows_affected();
    if deleted || closed > 0 {
        Ok(())
    } else {
        Err(DeleteTerminalSessionError::NotFound)
    }
}
