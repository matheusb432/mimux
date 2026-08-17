use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_models::{ProfileName, ProjectId};
use mimux_wire::{AddProfileProjectsApiError, AddProfileProjectsRequest};

use super::{paths::ProfileApiPath, query::reconcile_profile_queries_after_mutation};
use crate::shared::http::{client_api_error::EndpointApiError, http_client::HttpClient};

pub(crate) type AddProfileProjectsRequestError = EndpointApiError<AddProfileProjectsApiError>;

#[derive(Clone)]
pub(crate) struct AddProfileProjects {
    pub profile_name: ProfileName,
    pub project_ids: Vec<ProjectId>,
}

pub(crate) fn use_add_profile_projects(
    on_result: impl Fn(Result<(), AddProfileProjectsRequestError>) + 'static,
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
                .post_json_with_api_error(
                    &ProfileApiPath::ProfileProjects {
                        profile_name: &input.profile_name,
                    }
                    .to_string(),
                    &AddProfileProjectsRequest {
                        project_ids: input.project_ids,
                    },
                )
                .await;
            reconcile_profile_queries_after_mutation(query_client, &result).await;
            on_result(result);
        }
    })
}
