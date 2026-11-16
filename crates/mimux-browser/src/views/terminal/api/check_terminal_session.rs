use mimux_client::{MimuxClient, request};
use mimux_models::HostSession;
use mimux_wire::pb::CheckTerminalSessionRequest;

use crate::shared::grpc::RequestError;

pub(crate) async fn check_terminal_session(
    grpc_client: &MimuxClient,
    session: &HostSession,
) -> Result<bool, RequestError> {
    let session = grpc_client.gateway_machine().relative_session(session);
    let response = grpc_client
        .terminal_sessions()
        .check_terminal_session(request(CheckTerminalSessionRequest {
            session_name: session.name().to_string(),
            host: session.host().map(ToString::to_string),
        }))
        .await?;
    Ok(response.into_inner().live)
}
