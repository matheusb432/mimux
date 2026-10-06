use std::sync::Arc;

use mimux_models::{
    SessionName, TerminalShellLifecycle,
    terminal::{TerminalVisibility, dimensions::TerminalDimensions},
};
use thiserror::Error;

use super::resolve_terminal_target;
use crate::ports::{TerminalClient, TerminalClientError, TerminalSession};

pub struct OpenTerminal {
    pub session_name: SessionName,
    pub dimensions: TerminalDimensions,
    pub visibility: TerminalVisibility,
}

pub struct OpenedTerminal {
    pub session: Box<dyn TerminalSession>,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("terminal session does not exist: {session_name}")]
    SessionNotFound { session_name: SessionName },
    #[error("terminal target is unavailable: {session_name}")]
    TargetUnavailable { session_name: SessionName },
    #[error(transparent)]
    Terminal(#[from] TerminalClientError),
    #[error("preparing terminal target")]
    Preparation(#[source] anyhow::Error),
    #[error("terminal open worker failed")]
    Worker(#[source] tokio::task::JoinError),
}

pub async fn execute(
    command: OpenTerminal,
    lifecycle: TerminalShellLifecycle,
    database: &sqlx::SqlitePool,
    terminal: Arc<dyn TerminalClient>,
) -> Result<OpenedTerminal, Error> {
    let session_name = command.session_name;
    let Some(target) = resolve_terminal_target(lifecycle, database, session_name.clone())
        .await
        .map_err(Error::Preparation)?
    else {
        return Err(unavailable_error(lifecycle, session_name));
    };
    let session = tokio::task::spawn_blocking(move || {
        if !terminal.target_exists(&target)? {
            return Ok(None);
        }
        terminal
            .open(&target, command.dimensions, command.visibility)
            .map(Some)
    })
    .await
    .map_err(Error::Worker)??;
    let Some(session) = session else {
        return Err(unavailable_error(lifecycle, session_name));
    };

    Ok(OpenedTerminal { session })
}

fn unavailable_error(lifecycle: TerminalShellLifecycle, session_name: SessionName) -> Error {
    match lifecycle {
        TerminalShellLifecycle::Multiplexer(_) => Error::SessionNotFound { session_name },
        TerminalShellLifecycle::Shell => Error::TargetUnavailable { session_name },
    }
}
