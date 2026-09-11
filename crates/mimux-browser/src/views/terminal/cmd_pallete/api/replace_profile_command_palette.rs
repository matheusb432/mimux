use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{CmdPaletteMenuGraph, ProfileId};
use mimux_wire::pb::{CommandPaletteMenu, ReplaceProfileCommandPaletteRequest};

use super::query::profile_command_palette_query;
use crate::shared::grpc::RequestError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ReplaceProfileCommandPalette {
    pub(crate) profile_id: ProfileId,
    pub(crate) graph: CmdPaletteMenuGraph,
}

pub(crate) fn use_replace_profile_command_palette(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<ReplaceProfileCommandPalette, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |command: &ReplaceProfileCommandPalette| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let command = command.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = replace_profile_command_palette(&grpc_client, &command).await;
            reconcile_profile_command_palette_after_replace(query_client, &command, &result).await;
            on_result(result);
        }
    })
}

async fn replace_profile_command_palette(
    grpc_client: &MimuxClient,
    command: &ReplaceProfileCommandPalette,
) -> Result<(), RequestError> {
    grpc_client
        .command_palette()
        .replace_profile_command_palette(request(ReplaceProfileCommandPaletteRequest {
            profile_id: *command.profile_id.as_ref(),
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

async fn reconcile_profile_command_palette_after_replace(
    query_client: QueryClient,
    command: &ReplaceProfileCommandPalette,
    result: &Result<(), RequestError>,
) {
    let should_refetch = result.is_ok()
        || result
            .as_ref()
            .is_err_and(RequestError::requires_reconciliation);
    if should_refetch {
        query_client.invalidate_query(profile_command_palette_query(), command.profile_id);
        let _ = query_client
            .fetch_query_local(profile_command_palette_query(), &command.profile_id)
            .await;
    }
}
