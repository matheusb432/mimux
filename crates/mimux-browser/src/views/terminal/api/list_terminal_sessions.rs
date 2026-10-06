use mimux_client::{MimuxClient, request};
use mimux_models::SessionName;
use mimux_wire::pb::ListTerminalSessionsRequest;

use crate::shared::grpc::RequestError;

pub(in crate::views::terminal) async fn list_terminal_sessions(
    grpc_client: &MimuxClient,
) -> Result<Vec<SessionName>, RequestError> {
    grpc_client
        .terminal_sessions()
        .list_terminal_sessions(request(ListTerminalSessionsRequest {}))
        .await?
        .into_inner()
        .session_names
        .into_iter()
        .map(|value| SessionName::try_new(value).map_err(|_| RequestError::InvalidResponse))
        .collect()
}
