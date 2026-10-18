use mimux_client::{MimuxClient, request};
use mimux_models::{HostSession, RemoteHost, RemoteHostListing, RemoteHostSessions, SessionName};
use mimux_wire::pb::{self, ListTerminalSessionsRequest};

use crate::shared::grpc::RequestError;

/// This machine's sessions and each configured host's latest listing.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::views::terminal) struct TerminalSessionListing {
    /// This machine's sessions, then each listed host's running sessions.
    pub sessions: Vec<HostSession>,
    pub remote_hosts: Vec<RemoteHostSessions>,
}

pub(in crate::views::terminal) async fn list_terminal_sessions(
    grpc_client: &MimuxClient,
) -> Result<TerminalSessionListing, RequestError> {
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
        .map(decode_remote_host_sessions)
        .collect::<Result<Vec<_>, _>>()?;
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

fn decode_remote_host_sessions(
    state: pb::RemoteHostSessions,
) -> Result<RemoteHostSessions, RequestError> {
    use pb::remote_host_sessions::Listing;

    let host = RemoteHost::try_new(state.host).map_err(|_| RequestError::InvalidResponse)?;
    let listing = match state.listing {
        None => RemoteHostListing::Pending,
        Some(Listing::Running(running)) => RemoteHostListing::Running(
            running
                .session_names
                .into_iter()
                .map(decode_session_name)
                .collect::<Result<_, _>>()?,
        ),
        Some(Listing::Unreachable(reason)) => RemoteHostListing::Unreachable { reason },
    };
    Ok(RemoteHostSessions { host, listing })
}
