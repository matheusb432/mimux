use leptos::prelude::*;
use mimux_client::{MimuxClient, request};
use mimux_models::ProjectId;
use mimux_wire::pb::DisableProjectRequest;

use super::project_mutation::use_project_mutation;
use crate::shared::grpc::RequestError;

async fn disable_project(
    grpc_client: MimuxClient,
    project_id: ProjectId,
) -> Result<(), RequestError> {
    grpc_client
        .projects()
        .disable_project(request(DisableProjectRequest {
            project_id: project_id.to_string(),
        }))
        .await?;
    Ok(())
}

pub(crate) fn use_disable_project(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<ProjectId, ()> {
    use_project_mutation(disable_project, on_result)
}
