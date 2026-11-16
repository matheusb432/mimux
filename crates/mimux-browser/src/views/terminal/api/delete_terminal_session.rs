use mimux_client::{MimuxClient, host_request};
use mimux_models::HostSession;
use mimux_wire::pb::DeleteTerminalSessionRequest;

use crate::shared::grpc::RequestError;

pub(in crate::views::terminal) async fn delete_terminal_session(
    client: &MimuxClient,
    session: &HostSession,
) -> Result<(), RequestError> {
    let session = client.gateway_machine().relative_session(session);
    client
        .terminal_sessions()
        .delete_terminal_session(host_request(DeleteTerminalSessionRequest {
            session_name: session.name().to_string(),
            host: session.host().map(ToString::to_string),
        }))
        .await?;
    Ok(())
}
