use mimux_client::{MimuxClient, request};
use mimux_models::{ProjectId, SessionName};
use mimux_wire::v1::CreateProjectMuxSessionRequest;

use crate::shared::grpc::{EndpointApiError, endpoint_error};

pub(in crate::views::terminal) type CreateProjectMuxSessionRequestError = EndpointApiError;

pub(in crate::views::terminal) async fn create_project_mux_session(
    grpc_client: &MimuxClient,
    project_id: &ProjectId,
    session_name: &SessionName,
) -> Result<(), CreateProjectMuxSessionRequestError> {
    grpc_client
        .projects()
        .create_project_mux_session(request(CreateProjectMuxSessionRequest {
            project_id: project_id.to_string(),
            session_name: session_name.to_string(),
        }))
        .await
        .map(|_| ())
        .map_err(endpoint_error)
}
