use leptos::prelude::*;
use mimux_client::MimuxClient;
use mimux_models::ProjectId;

use super::project_mutation::use_project_mutation;
use crate::shared::grpc::RequestError;

async fn pause_project(
    grpc_client: MimuxClient,
    project_id: ProjectId,
) -> Result<(), RequestError> {
    Ok(grpc_client.pause_project(&project_id).await?)
}

pub(crate) fn use_pause_project(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<ProjectId, ()> {
    use_project_mutation(pause_project, on_result)
}
