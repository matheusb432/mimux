use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::MimuxClient;
use mimux_models::{ProjectAppearance, ProjectId};

use super::query::reconcile_project_queries_after_mutation;
use crate::shared::grpc::RequestError;

#[derive(Clone)]
pub(crate) struct SetProjectAppearance {
    pub project_id: ProjectId,
    pub appearance: ProjectAppearance,
}

pub(crate) fn use_set_project_appearance(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<SetProjectAppearance, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |input: &SetProjectAppearance| {
        let grpc_client = grpc_client.clone();
        let input = input.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = grpc_client
                .set_project_appearance(&input.project_id, &input.appearance)
                .await
                .map_err(RequestError::from);
            on_result(result.clone());
            reconcile_project_queries_after_mutation(query_client, &grpc_client, &result).await;
        }
    })
}
