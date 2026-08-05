use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_models::{ProfileName, SessionName};

use super::{ProfileApiPath, reconcile_profile_queries_after_mutation};
use crate::shared::http::{ClientApiError, HttpClient};

#[derive(Clone)]
pub(crate) struct DeleteProfileProject {
    pub profile_name: ProfileName,
    pub project_session_name: SessionName,
}

pub(crate) fn use_delete_profile_project(
    on_result: impl Fn(Result<(), ClientApiError>) + 'static,
) -> Action<DeleteProfileProject, ()> {
    let http_client = expect_context::<HttpClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |input: &DeleteProfileProject| {
        let http_client = http_client.clone();
        let query_client = query_client;
        let input = input.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = http_client
                .delete(
                    &ProfileApiPath::ProfileProject {
                        profile_name: &input.profile_name,
                        project_session_name: &input.project_session_name,
                    }
                    .to_string(),
                )
                .await;
            reconcile_profile_queries_after_mutation(query_client, &result).await;
            on_result(result);
        }
    })
}
