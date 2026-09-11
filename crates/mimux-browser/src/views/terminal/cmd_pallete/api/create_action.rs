use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{CmdPaletteActionConfiguration, CmdPaletteActionId};
use mimux_wire::pb::CreateCommandPaletteActionRequest;

use super::query::reconcile_action_queries_after_mutation;
use crate::shared::grpc::RequestError;

pub(crate) fn use_create_command_palette_action(
    on_result: impl Fn(Result<CmdPaletteActionId, RequestError>) + 'static,
) -> Action<CmdPaletteActionConfiguration, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |configuration: &CmdPaletteActionConfiguration| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let configuration = configuration.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = create_command_palette_action(&grpc_client, &configuration).await;
            reconcile_action_queries_after_mutation(query_client, &result).await;
            on_result(result);
        }
    })
}

async fn create_command_palette_action(
    grpc_client: &MimuxClient,
    configuration: &CmdPaletteActionConfiguration,
) -> Result<CmdPaletteActionId, RequestError> {
    let response = grpc_client
        .command_palette()
        .create_command_palette_action(request(CreateCommandPaletteActionRequest {
            configuration: Some(configuration.into()),
        }))
        .await?
        .into_inner();
    CmdPaletteActionId::try_new(response.command_palette_action_id)
        .map_err(|_| RequestError::InvalidResponse)
}
