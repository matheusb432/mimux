use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_models::{ProfileName, SessionName};
use mimux_wire::AddProfileProjectsRequest;

use super::{ProfileApiPath, reconcile_profile_queries_after_mutation};
use crate::shared::http::{ClientApiError, HttpClient};

#[derive(Clone)]
pub(crate) struct AddProfileProjects {
    pub profile_name: ProfileName,
    pub project_session_names: Vec<SessionName>,
}

pub(crate) fn use_add_profile_projects(
    on_result: impl Fn(Result<(), ClientApiError>) + 'static,
) -> Action<AddProfileProjects, ()> {
    let http_client = expect_context::<HttpClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |input: &AddProfileProjects| {
        let http_client = http_client.clone();
        let query_client = query_client;
        let input = input.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = http_client
                .post_json(
                    &ProfileApiPath::ProfileProjects {
                        profile_name: &input.profile_name,
                    }
                    .to_string(),
                    &AddProfileProjectsRequest {
                        project_session_names: input
                            .project_session_names
                            .iter()
                            .map(|project_session_name| project_session_name.as_ref().to_owned())
                            .collect(),
                    },
                )
                .await;
            reconcile_profile_queries_after_mutation(query_client, &result).await;
            on_result(result);
        }
    })
}
