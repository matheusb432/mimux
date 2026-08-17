use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_models::ProfileName;
use mimux_wire::{SetActiveProfileApiError, SetActiveProfileRequest};

use super::query::reconcile_profile_queries_after_mutation;
use crate::shared::http::{client_api_error::EndpointApiError, http_client::HttpClient};

pub(crate) type SetActiveProfileRequestError = EndpointApiError<SetActiveProfileApiError>;

pub(crate) fn use_set_active_profile(
    on_result: impl Fn(Result<(), SetActiveProfileRequestError>) + 'static,
) -> Action<ProfileName, ()> {
    let http_client = expect_context::<HttpClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |profile_name: &ProfileName| {
        let http_client = http_client.clone();
        let query_client = query_client;
        let profile_name = profile_name.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = http_client
                .post_json_with_api_error(
                    "/profiles/active",
                    &SetActiveProfileRequest { profile_name },
                )
                .await;
            reconcile_profile_queries_after_mutation(query_client, &result).await;
            on_result(result);
        }
    })
}
