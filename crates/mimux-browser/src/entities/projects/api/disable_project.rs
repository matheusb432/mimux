use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::ProjectId;
use mimux_wire::v1::DisableProjectRequest;

use super::query::reconcile_project_queries_after_mutation;
use crate::shared::grpc::EndpointApiError;

pub(crate) fn use_disable_project(
    on_result: impl Fn(Result<(), EndpointApiError>) + 'static,
) -> Action<ProjectId, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |project_id: &ProjectId| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let project_id = project_id.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result: Result<(), EndpointApiError> = async {
                let _response = grpc_client
                    .projects()
                    .disable_project(request(DisableProjectRequest {
                        project_id: project_id.to_string(),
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
