use leptos::prelude::*;
use mimux_client::{MimuxClient, request};
use mimux_models::ProjectId;
use mimux_wire::pb::{PauseProjectRequest, pause_project_request};

use super::project_mutation::use_project_mutation;
use crate::shared::grpc::RequestError;

async fn pause_project(
    grpc_client: MimuxClient,
    project_id: ProjectId,
) -> Result<(), RequestError> {
    grpc_client
        .projects()
        .pause_project(request(PauseProjectRequest {
            selection: Some(pause_project_request::Selection::ProjectId(
                project_id.to_string(),
            )),
        }))
        .await?;
    Ok(())
}

pub(crate) fn use_pause_project(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<ProjectId, ()> {
    use_project_mutation(pause_project, on_result)
}
