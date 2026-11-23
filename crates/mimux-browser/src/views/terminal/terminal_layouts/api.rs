use std::collections::BTreeMap;

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryScopeLocal};
use mimux_client::{MimuxClient, request};
use mimux_models::{
    CmdPaletteMenuId, CmdPaletteMenuPlacementOption,
    terminal_activity::TerminalTool,
    terminal_keybar::{TerminalKeybar, TerminalKeybarId},
    terminal_layout::{TerminalLayout, TerminalLayoutCatalog, TerminalLayoutId},
};
use mimux_wire::{
    pb,
    terminal_activity::{decode_tool, encode_tool},
};

use crate::{
    app::catalog_changes::catalog_query_options,
    shared::grpc::{RequestError, settle_mutation},
    views::{
        projects::api::query::use_list_projects,
        terminal::{
            terminal_activity::TerminalActivityContext,
            terminal_model::project_sessions::project_for_session,
            terminal_state::TerminalSessionsContext,
        },
    },
};

pub(super) fn layouts_query() -> QueryScopeLocal<(), Result<TerminalLayoutCatalog, RequestError>> {
    QueryScopeLocal::new(get_layouts).with_options(catalog_query_options())
}
pub(super) fn keybars_query() -> QueryScopeLocal<(), Result<Vec<TerminalKeybar>, RequestError>> {
    QueryScopeLocal::new(list_keybars).with_options(catalog_query_options())
}
pub(super) fn menus_query()
-> QueryScopeLocal<(), Result<Vec<CmdPaletteMenuPlacementOption>, RequestError>> {
    QueryScopeLocal::new(list_menus).with_options(catalog_query_options())
}

pub(crate) fn use_terminal_layouts() -> LocalResource<Result<TerminalLayoutCatalog, RequestError>> {
    expect_context::<QueryClient>().local_resource(layouts_query(), || ())
}
pub(crate) fn use_terminal_keybars() -> LocalResource<Result<Vec<TerminalKeybar>, RequestError>> {
    expect_context::<QueryClient>().local_resource(keybars_query(), || ())
}
pub(crate) fn use_root_menus()
-> LocalResource<Result<Vec<CmdPaletteMenuPlacementOption>, RequestError>> {
    expect_context::<QueryClient>().local_resource(menus_query(), || ())
}

pub(crate) fn invalidate_terminal_setups() {
    invalidate_terminal_setup_scopes(expect_context::<QueryClient>());
}
pub(crate) fn invalidate_terminal_setup_scopes(query_client: QueryClient) {
    query_client.invalidate_query_scope(layouts_query());
    query_client.invalidate_query_scope(keybars_query());
    query_client.invalidate_query_scope(menus_query());
}
pub(crate) fn use_keybar_metadata(
    id: TerminalKeybarId,
) -> Signal<Option<Result<TerminalKeybar, RequestError>>> {
    let resource = use_terminal_keybars();
    Signal::derive(move || {
        resource.get().map(|result| {
            result.and_then(|keybars| {
                keybars
                    .into_iter()
                    .find(|keybar| keybar.id() == id)
                    .ok_or(RequestError::InvalidResponse)
            })
        })
    })
}
pub(crate) fn use_menu_metadata(
    id: CmdPaletteMenuId,
) -> Signal<Option<Result<CmdPaletteMenuPlacementOption, RequestError>>> {
    let resource = use_root_menus();
    Signal::derive(move || {
        resource.get().map(|result| {
            result.and_then(|menus| {
                menus
                    .into_iter()
                    .find(|menu| menu.menu_id() == id)
                    .ok_or(RequestError::InvalidResponse)
            })
        })
    })
}
/// The layout the shown session's controls follow, which changes as a tool comes to its front
/// or leaves it, or as its stream shows a tool's companion or the session again.
pub(crate) fn use_effective_terminal_layout() -> Signal<Option<TerminalLayout>> {
    let layouts = use_terminal_layouts();
    let profile = crate::views::profiles::api::query::use_get_active_profile();
    let projects = use_list_projects();
    let sessions = expect_context::<TerminalSessionsContext>();
    let activity = use_context::<TerminalActivityContext>();
    let tool = Memo::new(move |_| {
        let name = sessions.active_terminal.get()?;
        match sessions
            .sessions
            .with(|terminals| terminals.shown_companion(&name))
        {
            Some(mimux_models::terminal::SessionCompanion::Tool(tool)) => Some(tool),
            Some(mimux_models::terminal::SessionCompanion::Scratch) => None,
            None => activity?.tool(&name),
        }
    });
    Signal::derive(move || {
        let catalog = layouts.get()?.ok()?;
        let projects = projects.get()?.ok()?;
        let selected = sessions
            .active_terminal
            .with(|name| {
                name.as_ref()
                    .and_then(|name| project_for_session(&projects, name))
                    .map(mimux_models::Project::terminal_layout)
            })
            .unwrap_or_default();
        let profile_layout = profile
            .get()
            .and_then(Result::ok)
            .flatten()
            .and_then(|profile| profile.terminal_layout());
        let id = catalog.session_layout_id(tool.get(), selected, profile_layout);
        catalog
            .layouts()
            .iter()
            .find(|layout| layout.id() == id)
            .cloned()
    })
}
async fn get_layouts() -> Result<TerminalLayoutCatalog, RequestError> {
    let response = expect_context::<MimuxClient>()
        .terminal_actions()
        .get_terminal_layouts(request(pb::GetTerminalLayoutsRequest {}))
        .await?
        .into_inner();
    let layouts = response
        .layouts
        .into_iter()
        .map(TerminalLayout::try_from)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| RequestError::InvalidResponse)?;
    let default = TerminalLayoutId::try_new(response.default_terminal_layout_id)
        .map_err(|_| RequestError::InvalidResponse)?;
    let tool_layout_ids = response
        .tool_layouts
        .into_iter()
        .filter_map(|tool_layout| {
            let layout = tool_layout.terminal_layout_id?;
            // A tool this build does not know has no controls here.
            let tool = decode_tool(tool_layout.tool)?;
            Some(
                TerminalLayoutId::try_new(layout)
                    .map(|layout| (tool, layout))
                    .map_err(|_| RequestError::InvalidResponse),
            )
        })
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    TerminalLayoutCatalog::try_new(layouts, default, tool_layout_ids)
        .map_err(|_| RequestError::InvalidResponse)
}
async fn list_keybars() -> Result<Vec<TerminalKeybar>, RequestError> {
    expect_context::<MimuxClient>()
        .terminal_actions()
        .list_terminal_keybars(request(pb::ListTerminalKeybarsRequest {}))
        .await?
        .into_inner()
        .keybars
        .into_iter()
        .map(TryInto::try_into)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| RequestError::InvalidResponse)
}
async fn list_menus() -> Result<Vec<CmdPaletteMenuPlacementOption>, RequestError> {
    expect_context::<MimuxClient>()
        .terminal_actions()
        .list_command_palette_root_menus(request(pb::ListCommandPaletteRootMenusRequest {}))
        .await?
        .into_inner()
        .menus
        .into_iter()
        .map(TryInto::try_into)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| RequestError::InvalidResponse)
}

pub(super) async fn create_layout(
    client: &MimuxClient,
    configuration: &mimux_models::terminal_layout::TerminalLayoutConfiguration,
) -> Result<TerminalLayoutId, RequestError> {
    let response = settle_mutation(
        client
            .terminal_actions()
            .create_terminal_layout(request(pb::CreateTerminalLayoutRequest {
                configuration: Some(configuration.into()),
            }))
            .await,
        invalidate_terminal_setups,
    )?
    .into_inner();
    TerminalLayoutId::try_new(response.terminal_layout_id)
        .map_err(|_| RequestError::InvalidResponse)
}
pub(super) async fn update_layout(
    client: &MimuxClient,
    id: TerminalLayoutId,
    changes: &mimux_models::terminal_layout::TerminalLayoutChanges,
) -> Result<(), RequestError> {
    settle_mutation(
        client
            .terminal_actions()
            .update_terminal_layout(request(pb::UpdateTerminalLayoutRequest {
                terminal_layout_id: *id.as_ref(),
                changes: Some(changes.into()),
            }))
            .await,
        invalidate_terminal_setups,
    )
    .map(drop)
}
pub(super) async fn delete_layout(
    client: &MimuxClient,
    id: TerminalLayoutId,
) -> Result<(), RequestError> {
    settle_mutation(
        client
            .terminal_actions()
            .delete_terminal_layout(request(pb::DeleteTerminalLayoutRequest {
                terminal_layout_id: *id.as_ref(),
            }))
            .await,
        || {
            invalidate_terminal_setups();
            crate::views::projects::api::query::invalidate_project_queries();
            crate::views::profiles::api::query::invalidate_profile_queries();
        },
    )
    .map(drop)
}
pub(super) async fn set_default_layout(
    client: &MimuxClient,
    id: TerminalLayoutId,
) -> Result<(), RequestError> {
    settle_mutation(
        client
            .terminal_actions()
            .set_default_terminal_layout(request(pb::SetDefaultTerminalLayoutRequest {
                terminal_layout_id: *id.as_ref(),
            }))
            .await,
        invalidate_terminal_setups,
    )
    .map(drop)
}
/// Gives `tool` the layout `layout` in every project, or leaves it showing the tab's own layout.
pub(super) async fn set_tool_layout(
    client: &MimuxClient,
    tool: TerminalTool,
    layout: Option<TerminalLayoutId>,
) -> Result<(), RequestError> {
    settle_mutation(
        client
            .terminal_actions()
            .set_terminal_tool_layout(request(pb::SetTerminalToolLayoutRequest {
                tool: encode_tool(tool).into(),
                terminal_layout_id: layout.map(|id| *id.as_ref()),
            }))
            .await,
        invalidate_terminal_setups,
    )
    .map(drop)
}
pub(super) async fn create_keybar(
    client: &MimuxClient,
    title: &mimux_models::terminal_keybar::TerminalKeybarTitle,
    actions: &mimux_models::TerminalKeybarConfiguration,
) -> Result<TerminalKeybarId, RequestError> {
    let result = settle_mutation(
        client
            .terminal_actions()
            .create_terminal_keybar(request(pb::CreateTerminalKeybarRequest {
                title: title.to_string(),
                actions: actions.placements().iter().map(|id| *id.as_ref()).collect(),
            }))
            .await,
        invalidate_terminal_setups,
    )?
    .into_inner();
    TerminalKeybarId::try_new(result.terminal_keybar_id).map_err(|_| RequestError::InvalidResponse)
}
pub(super) async fn create_menu(
    client: &MimuxClient,
    graph: &mimux_models::CmdPaletteMenuGraph,
) -> Result<CmdPaletteMenuId, RequestError> {
    let result = settle_mutation(
        client
            .terminal_actions()
            .create_command_palette_menu_graph(request(pb::CreateCommandPaletteMenuGraphRequest {
                graph: Some(graph.into()),
            }))
            .await,
        invalidate_terminal_setups,
    )?
    .into_inner();
    CmdPaletteMenuId::try_new(result.cmd_palette_menu_id).map_err(|_| RequestError::InvalidResponse)
}
pub(super) async fn delete_keybar(
    client: &MimuxClient,
    id: TerminalKeybarId,
) -> Result<(), RequestError> {
    settle_mutation(
        client
            .terminal_actions()
            .delete_terminal_keybar(request(pb::DeleteTerminalKeybarRequest {
                terminal_keybar_id: *id.as_ref(),
            }))
            .await,
        invalidate_terminal_setups,
    )
    .map(drop)
}
pub(super) async fn delete_menu(
    client: &MimuxClient,
    id: CmdPaletteMenuId,
) -> Result<(), RequestError> {
    settle_mutation(
        client
            .terminal_actions()
            .delete_command_palette_menu_graph(request(pb::DeleteCommandPaletteMenuGraphRequest {
                cmd_palette_menu_id: *id.as_ref(),
            }))
            .await,
        invalidate_terminal_setups,
    )
    .map(drop)
}
