use mimux_client::{MimuxClient, host_request};
use mimux_models::{ProjectId, RemoteHost, SessionName};
use mimux_wire::pb::CreateProjectTerminalSessionsRequest;

use crate::shared::grpc::RequestError;

/// Creates the project's sessions on `host`, through its own Mimux unless the app calls it.
pub(in crate::views::terminal) async fn create_project_terminal_sessions(
    grpc_client: &MimuxClient,
    project_id: &ProjectId,
    host: Option<&RemoteHost>,
    session_names: &[SessionName],
) -> Result<(), RequestError> {
    let host = grpc_client.gateway_machine().relative_host(host);
    grpc_client
        .projects()
        .create_project_terminal_sessions(host_request(CreateProjectTerminalSessionsRequest {
            project_id: project_id.to_string(),
            session_names: session_names.iter().map(ToString::to_string).collect(),
            host: host.as_ref().map(ToString::to_string),
        }))
        .await?;
    Ok(())
}
