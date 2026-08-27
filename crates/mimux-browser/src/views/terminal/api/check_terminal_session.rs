use mimux_client::{MimuxClient, request};
use mimux_models::SessionName;
use mimux_wire::v1::CheckTerminalSessionRequest;

use crate::shared::grpc::{EndpointApiError, endpoint_error};

pub(crate) type CheckTerminalSessionRequestError = EndpointApiError;

pub(crate) async fn check_terminal_session(
    grpc_client: &MimuxClient,
    session_name: &SessionName,
) -> Result<bool, CheckTerminalSessionRequestError> {
    grpc_client
        .terminal_sessions()
        .check_terminal_session(request(CheckTerminalSessionRequest {
            session_name: session_name.to_string(),
        }))
        .await
        .map(|response| response.into_inner().live)
        .map_err(endpoint_error)
}
