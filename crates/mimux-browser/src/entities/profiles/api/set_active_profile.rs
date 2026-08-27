use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::ProfileName;
use mimux_wire::v1::SetActiveProfileRequest;

use super::query::reconcile_profile_queries_after_mutation;
use crate::shared::grpc::{EndpointApiError, endpoint_error};

pub(crate) type SetActiveProfileRequestError = EndpointApiError;

pub(crate) fn use_set_active_profile(
    on_result: impl Fn(Result<(), SetActiveProfileRequestError>) + 'static,
) -> Action<ProfileName, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |profile_name: &ProfileName| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let profile_name = profile_name.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = grpc_client
                .profiles()
                .set_active_profile(request(SetActiveProfileRequest {
                    profile_name: profile_name.as_str().to_owned(),
                }))
                .await
                .map(|_| ())
                .map_err(endpoint_error);
            reconcile_profile_queries_after_mutation(query_client, &result).await;
            on_result(result);
        }
    })
}
