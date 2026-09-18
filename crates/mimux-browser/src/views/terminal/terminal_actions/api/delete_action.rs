use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::TerminalActionId;
use mimux_wire::pb::DeleteTerminalActionRequest;

use super::query::{reconcile_action_queries_after_mutation, terminal_actions_query};
use crate::shared::grpc::RequestError;

pub(crate) fn use_delete_terminal_action(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<TerminalActionId, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |action_id: &TerminalActionId| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let action_id = *action_id;
        let on_result = Rc::clone(&on_result);
        async move {
            let result = delete_terminal_action(&grpc_client, action_id).await;
            if result.is_ok() {
                query_client.invalidate_query_scope(terminal_actions_query());
                crate::views::terminal::terminal_layouts::controls::api::invalidate_control_appearances();
                on_result(result);
                return;
            }
            reconcile_action_queries_after_mutation(query_client, &result).await;
            on_result(result);
        }
    })
}

async fn delete_terminal_action(
    grpc_client: &MimuxClient,
    action_id: TerminalActionId,
) -> Result<(), RequestError> {
    grpc_client
        .terminal_actions()
        .delete_terminal_action(request(DeleteTerminalActionRequest {
            terminal_action_id: *action_id.as_ref(),
        }))
        .await?;
    Ok(())
}
