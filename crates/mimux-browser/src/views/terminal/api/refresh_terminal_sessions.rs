use mimux_client::{MimuxClient, request};
use mimux_models::{
    GatewayMachine, HostSession, RemoteHostListing, RemoteHostSessions, SessionName,
};
use mimux_wire::pb::{ListTerminalSessionsRequest, ListTerminalSessionsResponse};

use crate::shared::grpc::RequestError;

/// The answering box's sessions and each host it is configured with, in their latest listing.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::views::terminal) struct TerminalSessionListing {
    /// The box that answered, whose own sessions the listing names first.
    pub gateway: GatewayMachine,
    /// The box's sessions, then each listed host's running sessions, named by their machine.
    pub sessions: Vec<HostSession>,
    pub remote_hosts: Vec<RemoteHostSessions>,
}

/// Reads the latest available session snapshot. Listing also asks the server to list the
/// configured hosts again soon, so their changes follow on the remote hosts stream.
pub(in crate::views::terminal) async fn refresh_terminal_sessions(
    grpc_client: &MimuxClient,
) -> Result<TerminalSessionListing, RequestError> {
    let gateway = grpc_client.gateway_machine();
    let response = grpc_client
        .terminal_sessions()
        .list_terminal_sessions(request(ListTerminalSessionsRequest {}))
        .await?
        .into_inner();
    TerminalSessionListing::decode(response, gateway)
}

impl TerminalSessionListing {
    /// Reads the listing `gateway` answered, naming its own sessions by its name.
    pub(in crate::views::terminal) fn decode(
        response: ListTerminalSessionsResponse,
        gateway: GatewayMachine,
    ) -> Result<Self, RequestError> {
        let mut sessions = response
            .session_names
            .into_iter()
            .map(|value| decode_session_name(value).map(|name| gateway.session(name)))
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
        Ok(Self {
            gateway,
            sessions,
            remote_hosts,
        })
    }
}

impl From<&TerminalSessionListing> for ListTerminalSessionsResponse {
    fn from(listing: &TerminalSessionListing) -> Self {
        Self {
            session_names: listing
                .sessions
                .iter()
                .filter(|session| listing.gateway.runs(session.host()))
                .map(|session| session.name().to_string())
                .collect(),
            remote_hosts: listing
                .remote_hosts
                .iter()
                .cloned()
                .map(Into::into)
                .collect(),
        }
    }
}

fn decode_session_name(value: String) -> Result<SessionName, RequestError> {
    SessionName::try_new(value).map_err(|_| RequestError::InvalidResponse)
}
