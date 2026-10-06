use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{NewProject, ProfileId};
use mimux_wire::pb::CreateProjectRequest;

use super::query::reconcile_project_queries_after_mutation;
use crate::shared::grpc::RequestError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CreateProject {
    pub(crate) profile_id: Option<ProfileId>,
    pub(crate) project: NewProject,
}

async fn create_project(
    grpc_client: &MimuxClient,
    input: &CreateProject,
) -> Result<(), RequestError> {
    grpc_client
        .projects()
        .create_project(request(CreateProjectRequest {
            project: Some((&input.project).into()),
            profile_id: input.profile_id.map(|id| *id.as_ref()),
        }))
        .await?;
    Ok(())
}

pub(crate) fn use_create_project(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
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
            let result = create_project(&grpc_client, &input).await;
            reconcile_project_queries_after_mutation(query_client, &grpc_client, &result).await;
            if input.profile_id.is_some() {
                crate::views::profiles::api::query::reconcile_profile_queries_after_mutation(
                    query_client,
                    &result,
                )
                .await;
            }
            on_result(result);
        }
    })
}
