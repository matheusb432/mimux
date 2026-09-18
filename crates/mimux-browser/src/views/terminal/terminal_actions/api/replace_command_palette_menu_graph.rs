use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{CmdPaletteMenuGraph, CmdPaletteMenuId};
use mimux_wire::pb::{CommandPaletteMenu, ReplaceCommandPaletteMenuGraphRequest};

use super::query::command_palette_menu_graph_query;
use crate::shared::grpc::RequestError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ReplaceCommandPaletteMenuGraph {
    pub(crate) cmd_palette_menu_id: CmdPaletteMenuId,
    pub(crate) graph: CmdPaletteMenuGraph,
}

pub(crate) fn use_replace_command_palette_menu_graph(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<ReplaceCommandPaletteMenuGraph, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |command: &ReplaceCommandPaletteMenuGraph| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let command = command.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = replace_command_palette_menu_graph(&grpc_client, &command).await;
            reconcile_command_palette_menu_after_replace(query_client, &command, &result).await;
            on_result(result);
        }
    })
}

async fn replace_command_palette_menu_graph(
    grpc_client: &MimuxClient,
    command: &ReplaceCommandPaletteMenuGraph,
) -> Result<(), RequestError> {
    grpc_client
        .terminal_actions()
        .replace_command_palette_menu_graph(request(ReplaceCommandPaletteMenuGraphRequest {
            cmd_palette_menu_id: *command.cmd_palette_menu_id.as_ref(),
            root_command_palette_menu_id: *command.graph.root_menu_id().as_ref(),
            menus: command
                .graph
                .menus()
                .iter()
                .map(CommandPaletteMenu::from)
                .collect(),
        }))
        .await?;
    Ok(())
}

async fn reconcile_command_palette_menu_after_replace(
    query_client: QueryClient,
    command: &ReplaceCommandPaletteMenuGraph,
    result: &Result<(), RequestError>,
) {
    let should_refetch = result.is_ok()
        || result
            .as_ref()
            .is_err_and(RequestError::requires_reconciliation);
    if should_refetch {
        crate::views::terminal::terminal_layouts::api::invalidate_terminal_setups();
        query_client.invalidate_query(
            command_palette_menu_graph_query(),
            command.cmd_palette_menu_id,
        );
        let _ = query_client
            .fetch_query_local(
                command_palette_menu_graph_query(),
                &command.cmd_palette_menu_id,
            )
            .await;
    }
}
