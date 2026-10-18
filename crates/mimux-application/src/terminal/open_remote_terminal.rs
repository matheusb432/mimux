use mimux_models::{
    HostSession, RemoteHost, RemoteHostSessions, SessionName,
    terminal::dimensions::TerminalDimensions,
};
use thiserror::Error;

use super::open_terminal::OpenedTerminal;
use crate::ports::{RemoteHostClient, TerminalClientError};

pub struct OpenRemoteTerminal {
    pub host: RemoteHost,
    pub session_name: SessionName,
    pub dimensions: TerminalDimensions,
}

#[derive(Debug, Error)]
pub enum OpenRemoteTerminalError {
    #[error("{0} is not a configured remote host")]
    UnknownHost(RemoteHost),
    #[error("terminal session does not exist: {0}")]
    SessionNotFound(HostSession),
    #[error(transparent)]
    Terminal(#[from] TerminalClientError),
    #[error("terminal open worker failed")]
    Worker(#[source] tokio::task::JoinError),
}

/// Attaches to a session on a configured host unless the host's latest listing shows it ended;
/// while the host is unreachable or not yet listed, the attachment reports what it finds.
pub async fn execute(
    command: OpenRemoteTerminal,
    remote_hosts: &[RemoteHostSessions],
    client: &impl RemoteHostClient,
) -> Result<OpenedTerminal, OpenRemoteTerminalError> {
    let listing = remote_hosts
        .iter()
        .find(|state| state.host == command.host)
        .map(|state| &state.listing)
        .ok_or_else(|| OpenRemoteTerminalError::UnknownHost(command.host.clone()))?;
    if listing.lists_as_ended(&command.session_name) {
        return Err(OpenRemoteTerminalError::SessionNotFound(
            HostSession::remote(command.host, command.session_name),
        ));
    }
    let client = client.clone();
    let session = tokio::task::spawn_blocking(move || {
        client.open(&command.host, &command.session_name, command.dimensions)
    })
    .await
    .map_err(OpenRemoteTerminalError::Worker)??;
    Ok(OpenedTerminal { session })
}
