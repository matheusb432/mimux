use mimux_models::{RemoteHost, RemoteHostSessions, RemoteHostUnavailable, SessionName};
use thiserror::Error;

use super::remote_host_admission::{self, RemoteHostAdmissionError};
use crate::ports::{RemoteHostClient, RemoteHostCommandError, RemoteHostUnreachable};

#[derive(Debug)]
pub struct DeleteRemoteTerminalSession {
    pub host: RemoteHost,
    pub session_name: SessionName,
}

#[derive(Debug, Error)]
pub enum DeleteRemoteTerminalSessionError {
    #[error("{0} is not a configured remote host")]
    UnknownHost(RemoteHost),
    #[error("{} is not answering", .0.host())]
    HostUnavailable(Box<RemoteHostUnavailable>),
    #[error("terminal session not found")]
    NotFound,
    /// `ssh` did not reach the host the latest listing held as answering.
    #[error(transparent)]
    HostUnreachable(RemoteHostUnreachable),
    #[error("deleting terminal session on its host")]
    Remote(#[source] anyhow::Error),
    #[error("closing the deleted terminal's saved tab")]
    Persistence(#[source] sqlx::Error),
}

impl From<RemoteHostAdmissionError> for DeleteRemoteTerminalSessionError {
    fn from(error: RemoteHostAdmissionError) -> Self {
        match error {
            RemoteHostAdmissionError::UnknownHost(host) => Self::UnknownHost(host),
            RemoteHostAdmissionError::HostUnavailable(unavailable) => {
                Self::HostUnavailable(unavailable)
            }
        }
    }
}

/// Ends a session on a configured host through its own Mimux, then removes its saved project
/// tab in every profile before replying. A session already gone there with a tab here is still
/// deletable. A host the latest listing holds as not answering is refused before any connection,
/// keeping its tabs.
#[cqrsy::command]
pub async fn execute(
    command: DeleteRemoteTerminalSession,
    remote_hosts: &[RemoteHostSessions],
    client: &impl RemoteHostClient,
    database: &sqlx::SqlitePool,
) -> Result<(), DeleteRemoteTerminalSessionError> {
    remote_host_admission::admit(&command.host, remote_hosts)?;
    let deleted = client
        .delete_session(&command.host, &command.session_name)
        .await
        .map_err(|error| match error {
            RemoteHostCommandError::Unreachable(unreachable) => {
                DeleteRemoteTerminalSessionError::HostUnreachable(unreachable)
            }
            RemoteHostCommandError::Failed(error) => {
                DeleteRemoteTerminalSessionError::Remote(error)
            }
            refused @ RemoteHostCommandError::CheckoutMissing(_) => {
                DeleteRemoteTerminalSessionError::Remote(anyhow::Error::new(refused))
            }
        })?;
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
