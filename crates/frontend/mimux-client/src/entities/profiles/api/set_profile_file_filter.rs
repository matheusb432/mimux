use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_models::{ProfileFileFilter, ProfileName};
use mimux_wire::{SetProfileFileFilterApiError, SetProfileFileFilterRequest};

use super::{paths::ProfileApiPath, query::reconcile_profile_queries_after_mutation};
use crate::shared::http::{client_api_error::EndpointApiError, http_client::HttpClient};

pub(crate) type SetProfileFileFilterRequestError = EndpointApiError<SetProfileFileFilterApiError>;

#[derive(Clone)]
pub(crate) struct SetProfileFileFilter {
    pub profile_name: ProfileName,
    pub file_filter: ProfileFileFilter,
}

pub(crate) fn use_set_profile_file_filter(
    on_result: impl Fn(Result<(), SetProfileFileFilterRequestError>) + 'static,
) -> Action<SetProfileFileFilter, ()> {
    let http_client = expect_context::<HttpClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |input: &SetProfileFileFilter| {
        let http_client = http_client.clone();
        let query_client = query_client;
        let input = input.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = http_client
                .patch_json_with_api_error(
                    &ProfileApiPath::ProfileFileFilter {
                        profile_name: &input.profile_name,
                    }
                    .to_string(),
                    &SetProfileFileFilterRequest {
                        file_filter: input.file_filter,
                    },
                )
                .await;
            on_result(result.clone());
            reconcile_profile_queries_after_mutation(query_client, &result).await;
        }
    })
}
