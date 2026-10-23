use mimux_client::{MimuxClient, request};
use mimux_models::{HostSession, RemoteHostListing, RemoteHostSessions, SessionName};
use mimux_wire::pb::{ListTerminalSessionsRequest, RefreshRemoteHostsRequest};

use crate::shared::grpc::RequestError;

/// This machine's sessions and each configured host's latest listing.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::views::terminal) struct TerminalSessionListing {
    /// This machine's sessions, then each listed host's running sessions.
    pub sessions: Vec<HostSession>,
    pub remote_hosts: Vec<RemoteHostSessions>,
}

/// Requests fresh remote observations and reads the latest available session snapshot.
pub(in crate::views::terminal) async fn refresh_terminal_sessions(
    grpc_client: &MimuxClient,
) -> Result<TerminalSessionListing, RequestError> {
    grpc_client
        .terminal_sessions()
        .refresh_remote_hosts(request(RefreshRemoteHostsRequest {}))
        .await?;
    let response = grpc_client
        .terminal_sessions()
        .list_terminal_sessions(request(ListTerminalSessionsRequest {}))
        .await?
        .into_inner();
    let mut sessions = response
        .session_names
        .into_iter()
        .map(|value| decode_session_name(value).map(HostSession::local))
        .collect::<Result<Vec<_>, _>>()?;
    let remote_hosts = response
        .remote_hosts
        .into_iter()
        .map(RemoteHostSessions::try_from)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| RequestError::InvalidResponse)?;
    for state in &remote_hosts {
        if let RemoteHostListing::Running(running) = &state.listing {
            sessions.extend(
                running
                    .iter()
                    .map(|name| HostSession::remote(state.host.clone(), name.clone())),
            );
        }
    }
    Ok(TerminalSessionListing {
        sessions,
        remote_hosts,
    })
}

fn decode_session_name(value: String) -> Result<SessionName, RequestError> {
    SessionName::try_new(value).map_err(|_| RequestError::InvalidResponse)
}
