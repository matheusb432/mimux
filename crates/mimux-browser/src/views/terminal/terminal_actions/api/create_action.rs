use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{TerminalActionConfiguration, TerminalActionId};
use mimux_wire::pb::CreateTerminalActionRequest;

use super::query::reconcile_action_queries_after_mutation;
use crate::shared::grpc::RequestError;

/// Calls `on_result` with the dispatched configuration, since the view that dispatched it can be
/// disposed before the result arrives.
pub(crate) fn use_create_terminal_action(
    on_result: impl Fn(&TerminalActionConfiguration, Result<TerminalActionId, RequestError>) + 'static,
) -> Action<TerminalActionConfiguration, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |configuration: &TerminalActionConfiguration| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let configuration = configuration.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = create_terminal_action(&grpc_client, &configuration).await;
            reconcile_action_queries_after_mutation(query_client, &result).await;
            on_result(&configuration, result);
        }
    })
}

async fn create_terminal_action(
    grpc_client: &MimuxClient,
    configuration: &TerminalActionConfiguration,
) -> Result<TerminalActionId, RequestError> {
    let response = grpc_client
        .terminal_actions()
        .create_terminal_action(request(CreateTerminalActionRequest {
            configuration: Some(configuration.into()),
        }))
        .await?
        .into_inner();
    TerminalActionId::try_new(response.terminal_action_id)
        .map_err(|_| RequestError::InvalidResponse)
}
