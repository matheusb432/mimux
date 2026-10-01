use std::sync::Arc;

use mimux_models::{SessionName, TerminalShellLifecycle};
use thiserror::Error;

use super::resolve_terminal_target;
use crate::ports::{TerminalClient, TerminalClientError};

#[derive(Debug)]
pub struct CheckTerminalSession {
    pub session_name: SessionName,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckTerminalSessionOk {
    Live,
    Missing,
}

#[derive(Debug, Error)]
pub enum CheckTerminalSessionError {
    #[error("terminal target is unavailable")]
    TargetUnavailable,
    #[error("inspecting terminal target")]
    Inspection(#[source] TerminalClientError),
    #[error("preparing terminal target")]
    Preparation(#[source] anyhow::Error),
    #[error("terminal inspection worker failed")]
    Worker(#[source] tokio::task::JoinError),
}

pub async fn execute(
    query: CheckTerminalSession,
    lifecycle: TerminalShellLifecycle,
    database: &sqlx::SqlitePool,
    terminal: Arc<dyn TerminalClient>,
) -> Result<CheckTerminalSessionOk, CheckTerminalSessionError> {
    let Some(target) = resolve_terminal_target(lifecycle, database, query.session_name)
        .await
        .map_err(CheckTerminalSessionError::Preparation)?
    else {
        return match lifecycle {
            TerminalShellLifecycle::Multiplexer(_) => Ok(CheckTerminalSessionOk::Missing),
            TerminalShellLifecycle::Shell => Err(CheckTerminalSessionError::TargetUnavailable),
        };
    };
    let live = tokio::task::spawn_blocking(move || terminal.target_exists(&target))
        .await
        .map_err(CheckTerminalSessionError::Worker)?
        .map_err(CheckTerminalSessionError::Inspection)?;
    match (lifecycle, live) {
        (_, true) => Ok(CheckTerminalSessionOk::Live),
        (TerminalShellLifecycle::Multiplexer(_), false) => Ok(CheckTerminalSessionOk::Missing),
        (TerminalShellLifecycle::Shell, false) => Err(CheckTerminalSessionError::TargetUnavailable),
    }
}
