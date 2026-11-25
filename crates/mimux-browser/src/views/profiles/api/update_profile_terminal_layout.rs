use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::MimuxClient;
use mimux_models::{
    ProfileId, profiles::update::ObservedChange, terminal_layout::TerminalLayoutId,
};

use super::query::reconcile_profile_queries_after_mutation;
use crate::shared::grpc::RequestError;

#[derive(Clone)]
pub(crate) struct UpdateProfileTerminalLayout {
    pub(crate) profile: ProfileId,
    pub(crate) layout: Option<TerminalLayoutId>,
    pub(crate) observed: Option<TerminalLayoutId>,
}

pub(crate) fn use_update_profile_terminal_layout(
    on_result: impl Fn(Option<TerminalLayoutId>, Result<(), RequestError>) + 'static,
) -> Action<UpdateProfileTerminalLayout, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);
    Action::new_local(move |input: &UpdateProfileTerminalLayout| {
        let grpc_client = grpc_client.clone();
        let input = input.clone();
        let on_result = on_result.clone();
        async move {
            let result = grpc_client
                .update_profile_terminal_layout(
                    input.profile,
                    ObservedChange {
                        observed: input.observed,
                        replacement: input.layout,
                    },
                )
                .await
                .map_err(RequestError::from);
            on_result(input.layout, result.clone());
            reconcile_profile_queries_after_mutation(query_client, &result).await;
        }
    })
}
