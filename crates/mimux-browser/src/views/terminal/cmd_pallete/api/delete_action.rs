use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::CmdPaletteActionId;
use mimux_wire::pb::DeleteCommandPaletteActionRequest;

use super::query::{command_palette_actions_query, reconcile_action_queries_after_mutation};
use crate::shared::grpc::RequestError;

pub(crate) fn use_delete_command_palette_action(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<CmdPaletteActionId, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |action_id: &CmdPaletteActionId| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let action_id = *action_id;
        let on_result = Rc::clone(&on_result);
        async move {
            let result = delete_command_palette_action(&grpc_client, action_id).await;
            if result.is_ok() {
                query_client.invalidate_query_scope(command_palette_actions_query());
                on_result(result);
                return;
            }
            reconcile_action_queries_after_mutation(query_client, &result).await;
            on_result(result);
        }
    })
}

async fn delete_command_palette_action(
    grpc_client: &MimuxClient,
    action_id: CmdPaletteActionId,
) -> Result<(), RequestError> {
    grpc_client
        .command_palette()
        .delete_command_palette_action(request(DeleteCommandPaletteActionRequest {
            command_palette_action_id: *action_id.as_ref(),
        }))
        .await?;
    Ok(())
}
