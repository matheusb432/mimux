use std::time::Duration;

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use mimux_client::{MimuxClient, request};
use mimux_models::{
    CmdPaletteMenuGraph, CmdPaletteMenuId, TerminalAction, TerminalActionId,
    TerminalActionPlacements, TerminalKeybarConfiguration, terminal_keybar::TerminalKeybarId,
};
use mimux_wire::pb::{
    GetCommandPaletteMenuGraphRequest, GetTerminalActionPlacementsRequest,
    GetTerminalKeybarRequest, ListTerminalActionsRequest,
};

use crate::{
    shared::grpc::RequestError,
    views::terminal::terminal_layouts::api::use_effective_terminal_layout,
};

pub(crate) type CommandPaletteResource = LocalResource<Result<CmdPaletteMenuGraph, RequestError>>;
pub(crate) type TerminalKeybarResource =
    LocalResource<Result<TerminalKeybarConfiguration, RequestError>>;

pub(super) fn terminal_actions_query()
-> QueryScopeLocal<(), Result<Vec<TerminalAction>, RequestError>> {
    QueryScopeLocal::new(list_terminal_actions).with_options(command_palette_query_options())
}

pub(super) fn command_palette_menu_graph_query()
-> QueryScopeLocal<CmdPaletteMenuId, Result<CmdPaletteMenuGraph, RequestError>> {
    QueryScopeLocal::new(get_command_palette_menu_graph)
        .with_options(command_palette_query_options())
}

pub(super) fn terminal_keybar_query()
-> QueryScopeLocal<TerminalKeybarId, Result<TerminalKeybarConfiguration, RequestError>> {
    QueryScopeLocal::new(get_terminal_keybar).with_options(command_palette_query_options())
}

pub(super) fn action_placements_query()
-> QueryScopeLocal<TerminalActionId, Result<TerminalActionPlacements, RequestError>> {
    QueryScopeLocal::new(get_terminal_action_placements)
        .with_options(command_palette_query_options())
}

pub(crate) fn use_list_terminal_actions() -> LocalResource<Result<Vec<TerminalAction>, RequestError>>
{
    expect_context::<QueryClient>().local_resource(terminal_actions_query(), || ())
}

pub(crate) fn use_get_terminal_action_placements(
    action_id: TerminalActionId,
) -> LocalResource<Result<TerminalActionPlacements, RequestError>> {
    let action_id = StoredValue::new(action_id);
    expect_context::<QueryClient>()
        .local_resource(action_placements_query(), move || action_id.get_value())
}

pub(crate) fn use_get_command_palette_menu_graph(
    menu_id: CmdPaletteMenuId,
) -> CommandPaletteResource {
    expect_context::<QueryClient>()
        .local_resource(command_palette_menu_graph_query(), move || menu_id)
}
pub(crate) fn use_get_terminal_keybar(keybar_id: TerminalKeybarId) -> TerminalKeybarResource {
    expect_context::<QueryClient>().local_resource(terminal_keybar_query(), move || keybar_id)
}
pub(crate) fn use_active_command_palette()
-> LocalResource<Option<Result<CmdPaletteMenuGraph, RequestError>>> {
    let layout = use_effective_terminal_layout();
    // Most tab switches keep the same setup; do not reload cached data and rebuild its views.
    let menu_id = Memo::new(move |_| layout.get().map(|layout| layout.configuration().menu_id()));
    expect_context::<QueryClient>()
        .local_resource(command_palette_menu_graph_query(), move || menu_id.get())
}
pub(crate) fn use_active_terminal_keybar()
-> LocalResource<Option<Result<TerminalKeybarConfiguration, RequestError>>> {
    let layout = use_effective_terminal_layout();
    let keybar_id = Memo::new(move |_| {
        layout
            .get()
            .map(|layout| layout.configuration().keybar_id())
    });
    expect_context::<QueryClient>().local_resource(terminal_keybar_query(), move || keybar_id.get())
}

pub(super) async fn reconcile_action_queries_after_mutation<T>(
    query_client: QueryClient,
    result: &Result<T, RequestError>,
) {
    let requires_reconciliation = match result {
        Ok(_) => true,
        Err(error) => error.requires_reconciliation(),
    };
    if !requires_reconciliation {
        return;
    }

    query_client.invalidate_query_scope(terminal_actions_query());
    let _ = query_client
        .fetch_query_local(terminal_actions_query(), ())
        .await;
    let _ =
        crate::views::terminal::terminal_layouts::controls::api::reload_control_appearances().await;
}

pub(crate) fn invalidate_terminal_action_queries() {
    expect_context::<QueryClient>().invalidate_query_scope(terminal_actions_query());
}

pub(crate) fn invalidate_terminal_action_scopes(query_client: QueryClient) {
    query_client.invalidate_query_scope(terminal_actions_query());
    query_client.invalidate_query_scope(command_palette_menu_graph_query());
    query_client.invalidate_query_scope(terminal_keybar_query());
    query_client.invalidate_query_scope(action_placements_query());
}

pub(crate) fn invalidate_terminal_action_placement_query(action_id: TerminalActionId) {
    expect_context::<QueryClient>().invalidate_query(action_placements_query(), action_id);
}

pub(crate) fn invalidate_command_palette_menu_graph_query(profile_id: CmdPaletteMenuId) {
    expect_context::<QueryClient>()
        .invalidate_query(command_palette_menu_graph_query(), profile_id);
}

pub(crate) fn invalidate_terminal_keybar_query(profile_id: TerminalKeybarId) {
    expect_context::<QueryClient>().invalidate_query(terminal_keybar_query(), profile_id);
}

async fn list_terminal_actions() -> Result<Vec<TerminalAction>, RequestError> {
    let response = expect_context::<MimuxClient>()
        .terminal_actions()
        .list_terminal_actions(request(ListTerminalActionsRequest {}))
        .await?;

    response
        .into_inner()
        .actions
        .into_iter()
        .map(TerminalAction::try_from)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| RequestError::InvalidResponse)
}

async fn get_terminal_action_placements(
    action_id: TerminalActionId,
) -> Result<TerminalActionPlacements, RequestError> {
    expect_context::<MimuxClient>()
        .terminal_actions()
        .get_terminal_action_placements(request(GetTerminalActionPlacementsRequest {
            terminal_action_id: *action_id.as_ref(),
        }))
        .await?
        .into_inner()
        .placements
        .ok_or(RequestError::InvalidResponse)?
        .try_into()
        .map_err(|_| RequestError::InvalidResponse)
}

async fn get_command_palette_menu_graph(
    menu_id: CmdPaletteMenuId,
) -> Result<CmdPaletteMenuGraph, RequestError> {
    let response = expect_context::<MimuxClient>()
        .terminal_actions()
        .get_command_palette_menu_graph(request(GetCommandPaletteMenuGraphRequest {
            cmd_palette_menu_id: *menu_id.as_ref(),
        }))
        .await?;
    response
        .into_inner()
        .command_palette
        .ok_or(RequestError::InvalidResponse)?
        .try_into()
        .map_err(|_| RequestError::InvalidResponse)
}

async fn get_terminal_keybar(
    keybar_id: TerminalKeybarId,
) -> Result<TerminalKeybarConfiguration, RequestError> {
    let response = expect_context::<MimuxClient>()
        .terminal_actions()
        .get_terminal_keybar(request(GetTerminalKeybarRequest {
            terminal_keybar_id: *keybar_id.as_ref(),
        }))
        .await?;
    response
        .into_inner()
        .keybar
        .ok_or(RequestError::InvalidResponse)?
        .try_into()
        .map_err(|_| RequestError::InvalidResponse)
}

fn command_palette_query_options() -> QueryOptions {
    QueryOptions::new()
        .with_stale_time(Duration::from_secs(30))
        .with_gc_time(Duration::from_mins(5))
}
