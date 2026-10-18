use mimux_models::{RemoteHost, SessionName};
use thiserror::Error;

use crate::ports::RemoteHostClient;

#[derive(Debug)]
pub struct DeleteRemoteTerminalSession {
    pub host: RemoteHost,
    pub session_name: SessionName,
}

#[derive(Debug, Error)]
pub enum DeleteRemoteTerminalSessionError {
    #[error("{0} is not a configured remote host")]
    UnknownHost(RemoteHost),
    #[error("terminal session not found")]
    NotFound,
    #[error("deleting terminal session on its host")]
    Remote(#[source] anyhow::Error),
    #[error("closing the deleted terminal's saved tab")]
    Persistence(#[source] sqlx::Error),
}

/// Ends a session on a configured host through its own Mimux, then removes its saved project
/// tab in every profile before replying. A session already gone there with a tab here is still
/// deletable.
#[cqrsy::command]
pub async fn execute(
    command: DeleteRemoteTerminalSession,
    configured_hosts: &[RemoteHost],
    client: &impl RemoteHostClient,
    database: &sqlx::SqlitePool,
) -> Result<(), DeleteRemoteTerminalSessionError> {
    if !configured_hosts.contains(&command.host) {
        return Err(DeleteRemoteTerminalSessionError::UnknownHost(command.host));
    }
    let deleted = client
        .delete_session(&command.host, &command.session_name)
        .await
        .map_err(DeleteRemoteTerminalSessionError::Remote)?;
    let closed =
        sqlx::query("DELETE FROM project_terminal_tab WHERE host = ?1 AND session_name = ?2")
            .bind(command.host.as_ref())
            .bind(command.session_name.as_ref())
            .execute(database)
            .await
            .map_err(DeleteRemoteTerminalSessionError::Persistence)?
            .rows_affected();
    if deleted || closed > 0 {
        Ok(())
    } else {
        Err(DeleteRemoteTerminalSessionError::NotFound)
    }
}
