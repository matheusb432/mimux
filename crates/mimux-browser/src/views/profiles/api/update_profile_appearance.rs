use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::MimuxClient;
use mimux_models::{
    ProfileId,
    profiles::{appearance::ProfileAppearance, update::ObservedChange},
};

use super::query::reconcile_profile_queries_after_mutation;
use crate::shared::grpc::RequestError;

#[derive(Clone)]
pub(crate) struct UpdateProfileAppearance {
    pub profile_id: ProfileId,
    pub appearance: ProfileAppearance,
    pub appearance_observed: ProfileAppearance,
}

pub(crate) fn use_update_profile_appearance(
    on_result: impl Fn(ProfileAppearance, Result<(), RequestError>) + 'static,
) -> Action<UpdateProfileAppearance, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);
    Action::new_local(move |input: &UpdateProfileAppearance| {
        let grpc_client = grpc_client.clone();
        let input = input.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = grpc_client
                .update_profile_appearance(
                    input.profile_id,
                    ObservedChange {
                        observed: input.appearance_observed,
                        replacement: input.appearance,
                    },
                )
                .await
                .map_err(RequestError::from);
            on_result(input.appearance, result.clone());
            reconcile_profile_queries_after_mutation(query_client, &result).await;
        }
    })
}
