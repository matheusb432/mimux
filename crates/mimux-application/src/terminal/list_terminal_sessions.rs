use std::sync::Arc;

use mimux_models::SessionName;
use thiserror::Error;

use crate::ports::{TerminalClient, TerminalClientError};

#[derive(Debug)]
pub struct ListTerminalSessions;

#[derive(Debug, Error)]
pub enum ListTerminalSessionsError {
    #[error("inspecting terminal sessions")]
    Inspection(#[source] TerminalClientError),
    #[error("terminal inspection worker failed")]
    Worker(#[source] tokio::task::JoinError),
}

/// Returns the terminal sessions available under the active lifecycle.
#[cqrsy::query]
pub async fn execute(
    _query: ListTerminalSessions,
    terminal: Arc<dyn TerminalClient>,
) -> Result<Vec<SessionName>, ListTerminalSessionsError> {
    tokio::task::spawn_blocking(move || terminal.session_names())
        .await
        .map_err(ListTerminalSessionsError::Worker)?
        .map_err(ListTerminalSessionsError::Inspection)
}
