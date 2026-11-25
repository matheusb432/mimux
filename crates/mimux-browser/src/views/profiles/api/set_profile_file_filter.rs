use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::MimuxClient;
use mimux_models::{ProfileFileFilter, ProfileId};

use super::query::reconcile_profile_queries_after_mutation;
use crate::shared::grpc::RequestError;

#[derive(Clone)]
pub(crate) struct SetProfileFileFilter {
    pub profile_id: ProfileId,
    pub file_filter: ProfileFileFilter,
}

pub(crate) fn use_set_profile_file_filter(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<SetProfileFileFilter, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |input: &SetProfileFileFilter| {
        let grpc_client = grpc_client.clone();
        let input = input.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = grpc_client
                .set_profile_file_filter(input.profile_id, input.file_filter)
                .await
                .map_err(RequestError::from);
            on_result(result.clone());
            reconcile_profile_queries_after_mutation(query_client, &result).await;
        }
    })
}
