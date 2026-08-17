use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_models::{ProfileName, ProjectAppearance, ProjectId};
use mimux_wire::{SetProfileProjectAppearanceApiError, SetProfileProjectAppearanceRequest};

use super::{paths::ProfileApiPath, query::reconcile_profile_queries_after_mutation};
use crate::shared::http::{client_api_error::EndpointApiError, http_client::HttpClient};

pub(crate) type SetProfileProjectAppearanceRequestError =
    EndpointApiError<SetProfileProjectAppearanceApiError>;

#[derive(Clone)]
pub(crate) struct SetProfileProjectAppearance {
    pub profile_name: ProfileName,
    pub project_id: ProjectId,
    pub appearance: ProjectAppearance,
}

pub(crate) fn use_set_profile_project_appearance(
    on_result: impl Fn(Result<(), SetProfileProjectAppearanceRequestError>) + 'static,
) -> Action<SetProfileProjectAppearance, ()> {
    let http_client = expect_context::<HttpClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |input: &SetProfileProjectAppearance| {
        let http_client = http_client.clone();
        let query_client = query_client;
        let input = input.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = http_client
                .patch_json_with_api_error(
                    &ProfileApiPath::ProfileProjectAppearance {
                        profile_name: &input.profile_name,
                        project_id: &input.project_id,
                    }
                    .to_string(),
                    &SetProfileProjectAppearanceRequest {
                        icon: input.appearance.icon().clone(),
                        color_override: input.appearance.color_override(),
                    },
                )
                .await;
            reconcile_profile_queries_after_mutation(query_client, &result).await;
            on_result(result);
        }
    })
}
