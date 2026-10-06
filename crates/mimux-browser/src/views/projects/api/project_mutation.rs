use std::{future::Future, rc::Rc};

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::MimuxClient;
use mimux_models::ProjectId;

use super::query::reconcile_project_queries_after_mutation;
use crate::{
    shared::grpc::RequestError, views::profiles::api::query::invalidate_profile_queries_with_client,
};

pub(super) fn use_project_mutation<F, Fut>(
    mutation: F,
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<ProjectId, ()>
where
    F: Fn(MimuxClient, ProjectId) -> Fut + Clone + 'static,
    Fut: Future<Output = Result<(), RequestError>> + 'static,
{
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |project_id: &ProjectId| {
        let mutation = mutation.clone();
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let project_id = project_id.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = mutation(grpc_client.clone(), project_id).await;
            on_result(result.clone());
            invalidate_profile_queries_with_client(query_client);
            reconcile_project_queries_after_mutation(query_client, &grpc_client, &result).await;
        }
    })
}
