use leptos::prelude::*;
use mimux_client::{MimuxClient, request};
use mimux_models::ProjectId;
use mimux_wire::pb::{ResumeProjectRequest, resume_project_request};

use super::project_mutation::use_project_mutation;
use crate::shared::grpc::RequestError;

async fn resume_project(
    grpc_client: MimuxClient,
    project_id: ProjectId,
) -> Result<(), RequestError> {
    grpc_client
        .projects()
        .resume_project(request(ResumeProjectRequest {
            selection: Some(resume_project_request::Selection::ProjectId(
                project_id.to_string(),
            )),
        }))
        .await?;
    Ok(())
}

pub(crate) fn use_resume_project(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<ProjectId, ()> {
    use_project_mutation(resume_project, on_result)
}
