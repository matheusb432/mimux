use leptos::prelude::*;
use mimux_client::{MimuxClient, request};
use mimux_models::ProjectId;
use mimux_wire::pb::DeleteProjectRequest;

use super::project_mutation::use_project_mutation;
use crate::shared::grpc::RequestError;

async fn delete_project(
    grpc_client: MimuxClient,
    project_id: ProjectId,
) -> Result<(), RequestError> {
    grpc_client
        .projects()
        .delete_project(request(DeleteProjectRequest {
            project_id: project_id.to_string(),
        }))
        .await?;
    Ok(())
}

pub(crate) fn use_delete_project(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<ProjectId, ()> {
    use_project_mutation(delete_project, on_result)
}
