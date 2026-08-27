use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{ProfileName, ProjectId};
use mimux_wire::v1::AddProfileProjectsRequest;

use super::query::reconcile_profile_queries_after_mutation;
use crate::shared::grpc::{EndpointApiError, endpoint_error};

pub(crate) type AddProfileProjectsRequestError = EndpointApiError;

#[derive(Clone)]
pub(crate) struct AddProfileProjects {
    pub profile_name: ProfileName,
    pub project_ids: Vec<ProjectId>,
}

pub(crate) fn use_add_profile_projects(
    on_result: impl Fn(Result<(), AddProfileProjectsRequestError>) + 'static,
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
            let result = grpc_client
                .profiles()
                .add_profile_projects(request(AddProfileProjectsRequest {
                    profile_name: input.profile_name.as_str().to_owned(),
                    project_ids: input.project_ids.iter().map(ToString::to_string).collect(),
                }))
                .await
                .map(|_| ())
                .map_err(endpoint_error);
            // Notify the mounted form before query invalidation can replace its reactive owner.
            on_result(result.clone());
            reconcile_profile_queries_after_mutation(query_client, &result).await;
        }
    })
}
