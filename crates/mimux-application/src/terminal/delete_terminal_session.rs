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
}

#[cqrsy::command]
pub async fn execute(
    command: DeleteTerminalSession,
    terminal: Arc<dyn TerminalClient>,
) -> Result<(), DeleteTerminalSessionError> {
    let deleted = tokio::task::spawn_blocking(move || terminal.delete(&command.session_name))
        .await
        .map_err(DeleteTerminalSessionError::Worker)?
        .map_err(DeleteTerminalSessionError::Terminal)?;
    if deleted {
        Ok(())
    } else {
        Err(DeleteTerminalSessionError::NotFound)
    }
}
