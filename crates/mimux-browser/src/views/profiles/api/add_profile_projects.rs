use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{ProfileId, ProjectId};
use mimux_wire::pb::AddProfileProjectsRequest;

use super::query::reconcile_profile_queries_after_mutation;
use crate::shared::grpc::RequestError;

#[derive(Clone)]
pub(crate) struct AddProfileProjects {
    pub profile_id: ProfileId,
    pub project_ids: Vec<ProjectId>,
}

async fn add_profile_projects(
    grpc_client: &MimuxClient,
    input: &AddProfileProjects,
) -> Result<(), RequestError> {
    grpc_client
        .profiles()
        .add_profile_projects(request(AddProfileProjectsRequest {
            profile_id: *input.profile_id.as_ref(),
            project_ids: input.project_ids.iter().map(ToString::to_string).collect(),
        }))
        .await?;
    Ok(())
}

pub(crate) fn use_add_profile_projects(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<AddProfileProjects, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |input: &AddProfileProjects| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let input = input.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = add_profile_projects(&grpc_client, &input).await;
            // Notify the mounted form before query invalidation can replace its reactive owner.
            on_result(result.clone());
            reconcile_profile_queries_after_mutation(query_client, &result).await;
        }
    })
}
