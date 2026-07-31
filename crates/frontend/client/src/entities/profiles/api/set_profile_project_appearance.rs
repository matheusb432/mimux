use std::rc::Rc;

use leptos::prelude::*;
use models::{ProfileName, ProjectAppearance, SessionName};
use wire::SetProfileProjectAppearanceRequest;

use super::{ProfileApiPath, reconcile_profile_queries_after_mutation};
use crate::shared::http::{ClientApiError, HttpClient};

#[derive(Clone)]
pub(crate) struct SetProfileProjectAppearance {
    pub profile_name: ProfileName,
    pub project_session_name: SessionName,
    pub appearance: ProjectAppearance,
}

pub(crate) fn use_set_profile_project_appearance(
    on_result: impl Fn(Result<(), ClientApiError>) + 'static,
) -> Action<SetProfileProjectAppearance, ()> {
    let http_client = expect_context::<HttpClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |input: &SetProfileProjectAppearance| {
        let http_client = http_client.clone();
        let input = input.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = http_client
                .patch_json(
                    &ProfileApiPath::ProfileProjectAppearance {
                        profile_name: &input.profile_name,
                        project_session_name: &input.project_session_name,
                    }
                    .to_string(),
                    &SetProfileProjectAppearanceRequest {
                        icon: input.appearance.icon().as_str().to_owned(),
                        color: input.appearance.color().as_str().to_owned(),
                    },
                )
                .await;
            reconcile_profile_queries_after_mutation(&result).await;
            on_result(result);
        }
    })
}
