use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::ProjectId;
use mimux_wire::v1::CreateProjectRequest;

use super::query::reconcile_project_queries_after_mutation;
use crate::{entities::projects::ProjectMetadata, shared::grpc::EndpointApiError};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CreateProject {
    pub(crate) project_id: ProjectId,
    pub(crate) metadata: ProjectMetadata,
}

pub(crate) fn use_create_project(
    on_result: impl Fn(Result<(), EndpointApiError>) + 'static,
) -> Action<CreateProject, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |input: &CreateProject| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let input = input.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result: Result<(), EndpointApiError> = async {
                let _response = grpc_client
                    .projects()
                    .create_project(request(CreateProjectRequest {
                        project_id: input.project_id.to_string(),
                        display_name: input.metadata.display_name.to_string(),
                        directory: input.metadata.directory.to_string(),
                        mux_session_name: input.metadata.mux_session_name.to_string(),
                        color: None,
                    }))
                    .await?;
                Ok(())
            }
            .await;
            on_result(result.clone());
            reconcile_project_queries_after_mutation(query_client, &result).await;
        }
    })
}
