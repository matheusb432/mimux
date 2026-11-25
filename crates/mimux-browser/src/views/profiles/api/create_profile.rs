use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::MimuxClient;
use mimux_models::{ProfileId, ProfileName};

use super::query::reconcile_profile_queries_after_mutation;
use crate::shared::grpc::RequestError;

pub(crate) fn use_create_profile(
    on_result: impl Fn(Result<ProfileId, RequestError>) + 'static,
) -> Action<ProfileName, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |profile_name: &ProfileName| {
        let grpc_client = grpc_client.clone();
        let profile_name = profile_name.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = grpc_client
                .create_profile(&profile_name)
                .await
                .map_err(RequestError::from);
            reconcile_profile_queries_after_mutation(query_client, &result).await;
            on_result(result);
        }
    })
}
