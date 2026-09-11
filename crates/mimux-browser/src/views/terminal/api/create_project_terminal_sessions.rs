use mimux_client::{MimuxClient, request};
use mimux_models::{ProjectId, SessionName};
use mimux_wire::pb::CreateProjectTerminalSessionsRequest;

use crate::shared::grpc::RequestError;

pub(in crate::views::terminal) async fn create_project_terminal_sessions(
    grpc_client: &MimuxClient,
    project_id: &ProjectId,
    session_names: &[SessionName],
) -> Result<(), RequestError> {
    grpc_client
        .projects()
        .create_project_terminal_sessions(request(CreateProjectTerminalSessionsRequest {
            project_id: project_id.to_string(),
            session_names: session_names.iter().map(ToString::to_string).collect(),
        }))
        .await?;
    Ok(())
}
