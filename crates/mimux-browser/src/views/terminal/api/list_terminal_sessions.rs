use mimux_client::{MimuxClient, request};
use mimux_models::SessionName;
use mimux_wire::v1::ListTerminalSessionsRequest;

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
        .map(|value| {
            let session_name =
                SessionName::try_new(value.clone()).map_err(|_| RequestError::InvalidResponse)?;
            if session_name.as_ref() != value {
                return Err(RequestError::InvalidResponse);
            }
            Ok(session_name)
        })
        .collect()
}
