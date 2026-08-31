use mimux_client::{MimuxClient, request};
use mimux_models::SessionName;
use mimux_wire::v1::CheckTerminalSessionRequest;

use crate::shared::grpc::RequestError;

pub(crate) async fn check_terminal_session(
    grpc_client: &MimuxClient,
    session_name: &SessionName,
) -> Result<bool, RequestError> {
    let response = grpc_client
        .terminal_sessions()
        .check_terminal_session(request(CheckTerminalSessionRequest {
            session_name: session_name.to_string(),
        }))
        .await?;
    Ok(response.into_inner().live)
}
