use mimux_client::{MimuxClient, request};
use mimux_models::{ProjectId, ProjectMuxSessions, SessionName};
use mimux_wire::v1::{CreateProjectMuxSessionRequest, ListProjectMuxSessionsRequest};

use crate::shared::grpc::{EndpointApiError, endpoint_error, invalid_response};

pub(in crate::views::terminal) type ListProjectMuxSessionsRequestError = EndpointApiError;
pub(in crate::views::terminal) type CreateProjectMuxSessionsRequestError = EndpointApiError;

pub(in crate::views::terminal) async fn list_project_mux_sessions(
    grpc_client: &MimuxClient,
) -> Result<Vec<ProjectMuxSessions>, ListProjectMuxSessionsRequestError> {
    grpc_client
        .projects()
        .list_project_mux_sessions(request(ListProjectMuxSessionsRequest {}))
        .await
        .map_err(endpoint_error)?
        .into_inner()
        .projects
        .into_iter()
        .map(ProjectMuxSessions::try_from)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| invalid_response())
}

pub(in crate::views::terminal) async fn create_project_mux_sessions(
    grpc_client: &MimuxClient,
    project_id: &ProjectId,
    session_names: Vec<SessionName>,
) -> Result<(), CreateProjectMuxSessionsRequestError> {
    let mut projects = grpc_client.projects();
    for session_name in session_names {
        projects
            .create_project_mux_session(request(CreateProjectMuxSessionRequest {
                project_id: project_id.to_string(),
                session_name: session_name.to_string(),
            }))
            .await
            .map_err(endpoint_error)?;
    }
    Ok(())
}
