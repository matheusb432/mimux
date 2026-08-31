use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{CmdPaletteActionConfiguration, CmdPaletteActionId};
use mimux_wire::v1::UpdateCommandPaletteActionRequest;

use super::query::reconcile_action_queries_after_mutation;
use crate::shared::grpc::RequestError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct UpdateCommandPaletteAction {
    pub(crate) action_id: CmdPaletteActionId,
    pub(crate) configuration: CmdPaletteActionConfiguration,
}

pub(crate) fn use_update_command_palette_action(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<UpdateCommandPaletteAction, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |command: &UpdateCommandPaletteAction| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let command = command.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = update_command_palette_action(&grpc_client, &command).await;
            reconcile_action_queries_after_mutation(query_client, &result).await;
            on_result(result);
        }
    })
}

async fn update_command_palette_action(
    grpc_client: &MimuxClient,
    command: &UpdateCommandPaletteAction,
) -> Result<(), RequestError> {
    grpc_client
        .command_palette()
        .update_command_palette_action(request(UpdateCommandPaletteActionRequest {
            command_palette_action_id: *command.action_id.as_ref(),
            configuration: Some((&command.configuration).into()),
        }))
        .await?;
    Ok(())
}
