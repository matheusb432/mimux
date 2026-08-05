use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_models::ProfileName;
use mimux_wire::SetActiveProfileRequest;

use super::reconcile_profile_queries_after_mutation;
use crate::shared::http::{ClientApiError, HttpClient};

pub(crate) fn use_set_active_profile(
    on_result: impl Fn(Result<(), ClientApiError>) + 'static,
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
                .post_json(
                    "/profiles/active",
                    &SetActiveProfileRequest {
                        profile_name: profile_name.as_str().to_owned(),
                    },
                )
                .await;
            reconcile_profile_queries_after_mutation(query_client, &result).await;
            on_result(result);
        }
    })
}
