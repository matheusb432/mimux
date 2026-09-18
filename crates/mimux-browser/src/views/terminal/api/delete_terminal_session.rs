use mimux_client::{MimuxClient, request};
use mimux_models::SessionName;
use mimux_wire::pb::DeleteTerminalSessionRequest;

use crate::shared::grpc::RequestError;

pub(in crate::views::terminal) async fn delete_terminal_session(
    client: &MimuxClient,
    session_name: &SessionName,
) -> Result<(), RequestError> {
    client
        .terminal_sessions()
        .delete_terminal_session(request(DeleteTerminalSessionRequest {
            session_name: session_name.to_string(),
        }))
        .await?;
    Ok(())
}
