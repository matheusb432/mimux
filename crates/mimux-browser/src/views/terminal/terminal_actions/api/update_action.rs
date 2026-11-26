use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{TerminalActionConfiguration, TerminalActionId};
use mimux_wire::pb::UpdateTerminalActionRequest;

use super::query::reconcile_action_queries_after_mutation;
use crate::shared::grpc::RequestError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct UpdateTerminalAction {
    pub(crate) action_id: TerminalActionId,
    pub(crate) configuration: TerminalActionConfiguration,
    pub(crate) configuration_observed: TerminalActionConfiguration,
}

/// Calls `on_result` with the dispatched input, since the view that dispatched it can be disposed
/// before the result arrives, as when the catalog reload a save triggers replaces it.
pub(crate) fn use_update_terminal_action(
    on_result: impl Fn(&UpdateTerminalAction, Result<(), RequestError>) + 'static,
) -> Action<UpdateTerminalAction, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |command: &UpdateTerminalAction| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let command = command.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = update_terminal_action(&grpc_client, &command).await;
            reconcile_action_queries_after_mutation(query_client, &result).await;
            on_result(&command, result);
        }
    })
}

async fn update_terminal_action(
    grpc_client: &MimuxClient,
    command: &UpdateTerminalAction,
) -> Result<(), RequestError> {
    grpc_client
        .terminal_actions()
        .update_terminal_action(request(UpdateTerminalActionRequest {
            terminal_action_id: *command.action_id.as_ref(),
            configuration: Some((&command.configuration).into()),
            configuration_observed: Some((&command.configuration_observed).into()),
        }))
        .await?;
    Ok(())
}
