use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_models::ProfileName;
use mimux_wire::SetProfileFileAccessRequest;

use super::{ProfileApiPath, reconcile_profile_queries_after_mutation};
use crate::shared::http::{ClientApiError, HttpClient};

#[derive(Clone)]
pub(crate) struct SetProfileFileAccess {
    pub profile_name: ProfileName,
    pub all_files_enabled: bool,
}

pub(crate) fn use_set_profile_file_access(
    on_result: impl Fn(Result<(), ClientApiError>) + 'static,
) -> Action<SetProfileFileAccess, ()> {
    let http_client = expect_context::<HttpClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |input: &SetProfileFileAccess| {
        let http_client = http_client.clone();
        let query_client = query_client;
        let input = input.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = http_client
                .patch_json(
                    &ProfileApiPath::ProfileFileAccess {
                        profile_name: &input.profile_name,
                    }
                    .to_string(),
                    &SetProfileFileAccessRequest {
                        all_files_enabled: input.all_files_enabled,
                    },
                )
                .await;
            reconcile_profile_queries_after_mutation(query_client, &result).await;
            on_result(result);
        }
    })
}
