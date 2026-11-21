use mimux_application::{
    terminal_actions,
    terminal_actions::{
        create_cmd_palette_menu_graph, create_terminal_keybar, delete_cmd_palette_menu_graph,
        delete_terminal_keybar,
    },
    terminal_layouts::{
        self, TerminalLayoutError, create_terminal_layout, delete_terminal_layout,
        get_terminal_layouts, list_cmd_palette_root_menus, list_terminal_keybars,
        set_default_terminal_layout, set_terminal_tool_layout, update_terminal_layout,
    },
};
use mimux_models::{
    CmdPaletteMenuId, terminal_activity::TerminalTool, terminal_keybar::TerminalKeybarId,
    terminal_layout::TerminalLayoutId,
};
use mimux_wire::{
    decode_command_palette_graph, decode_terminal_keybar_configuration, pb,
    terminal_activity::{decode_tool, encode_tool},
};
use tonic::{Code, Request, Response, Status};

use crate::{
    grpc::{acquire_database_connection, error_detail, invalid_argument, logged_status, status},
    state::AppState,
};

fn layout_id(id: i64) -> Result<TerminalLayoutId, Status> {
    TerminalLayoutId::try_new(id).map_err(|_| invalid_argument("terminal_layout_id"))
}
fn setup_error(error: TerminalLayoutError) -> Status {
    let (code, reason, message) = match error {
        TerminalLayoutError::NotFound | TerminalLayoutError::SetupNotFound => (
            Code::NotFound,
            pb::ErrorReason::NotFound,
            "terminal setup was not found",
        ),
        TerminalLayoutError::TitleAlreadyExists => (
            Code::AlreadyExists,
            pb::ErrorReason::AlreadyExists,
            "terminal layout title is already in use",
        ),
        TerminalLayoutError::InUse => (
            Code::FailedPrecondition,
            pb::ErrorReason::TerminalSetupInUse,
            "terminal setup is in use",
        ),
        TerminalLayoutError::LimitReached => (
            Code::ResourceExhausted,
            pb::ErrorReason::TerminalSetupLimitReached,
            "terminal setup limit reached",
        ),
        TerminalLayoutError::Unexpected(error) => {
            return logged_status(
                "terminal setup operation failed",
                &error,
                Code::Internal,
                "terminal setup operation failed",
                error_detail(pb::ErrorReason::Unexpected),
            );
        }
    };
    status(code, message, error_detail(reason))
}

pub(super) async fn get_terminal_layouts(
    state: &AppState,
    request: Request<pb::GetTerminalLayoutsRequest>,
) -> Result<Response<pb::GetTerminalLayoutsResponse>, Status> {
    let request = request.into_inner();
    let _ = request;
    let query = terminal_layouts::get_terminal_layouts::GetTerminalLayouts;
    let mut connection = acquire_database_connection(&state.database).await?;
    let result = get_terminal_layouts::execute(query, &mut connection)
        .await
        .map_err(setup_error)?;
    Ok(Response::new(pb::GetTerminalLayoutsResponse {
        layouts: result.layouts().iter().map(Into::into).collect(),
        default_terminal_layout_id: *result.default_layout_id().as_ref(),
        tool_layouts: TerminalTool::ALL
            .into_iter()
            .map(|tool| pb::TerminalToolLayout {
                tool: encode_tool(tool).into(),
                terminal_layout_id: result.tool_layout_id(tool).map(|id| *id.as_ref()),
            })
            .collect(),
    }))
}

pub(super) async fn create_terminal_layout(
    state: &AppState,
    request: Request<pb::CreateTerminalLayoutRequest>,
) -> Result<Response<pb::CreateTerminalLayoutResponse>, Status> {
    let request = request.into_inner();

    let command = terminal_layouts::create_terminal_layout::CreateTerminalLayout {
        configuration: request
            .configuration
            .ok_or_else(|| invalid_argument("configuration"))?
            .try_into()
            .map_err(|_| invalid_argument("configuration"))?,
    };
    let mut connection = acquire_database_connection(&state.database).await?;
    let result = create_terminal_layout::execute(command, &mut connection)
        .await
        .map_err(setup_error)?;
    Ok(Response::new(pb::CreateTerminalLayoutResponse {
        terminal_layout_id: *result.as_ref(),
    }))
}

pub(super) async fn update_terminal_layout(
    state: &AppState,
    request: Request<pb::UpdateTerminalLayoutRequest>,
) -> Result<Response<pb::UpdateTerminalLayoutResponse>, Status> {
    let request = request.into_inner();
    let raw = request.changes.ok_or_else(|| invalid_argument("changes"))?;
    let changes = raw.try_into().map_err(|_| invalid_argument("changes"))?;
    let command = terminal_layouts::update_terminal_layout::UpdateTerminalLayout {
        id: layout_id(request.terminal_layout_id)?,
        changes,
    };
    let mut connection = acquire_database_connection(&state.database).await?;
    update_terminal_layout::execute(command, &mut connection)
        .await
        .map_err(setup_error)?;
    Ok(Response::new(pb::UpdateTerminalLayoutResponse {}))
}

pub(super) async fn delete_terminal_layout(
    state: &AppState,
    request: Request<pb::DeleteTerminalLayoutRequest>,
) -> Result<Response<pb::DeleteTerminalLayoutResponse>, Status> {
    let request = request.into_inner();

    let command = terminal_layouts::delete_terminal_layout::DeleteTerminalLayout {
        id: layout_id(request.terminal_layout_id)?,
    };
    delete_terminal_layout::execute(command, &state.db)
        .await
        .map_err(setup_error)?;
    Ok(Response::new(pb::DeleteTerminalLayoutResponse {}))
}

pub(super) async fn set_default_terminal_layout(
    state: &AppState,
    request: Request<pb::SetDefaultTerminalLayoutRequest>,
) -> Result<Response<pb::SetDefaultTerminalLayoutResponse>, Status> {
    let request = request.into_inner();

    let command = terminal_layouts::set_default_terminal_layout::SetDefaultTerminalLayout {
        id: layout_id(request.terminal_layout_id)?,
    };
    let mut connection = acquire_database_connection(&state.database).await?;
    set_default_terminal_layout::execute(command, &mut connection)
        .await
        .map_err(setup_error)?;
    Ok(Response::new(pb::SetDefaultTerminalLayoutResponse {}))
}

pub(super) async fn set_terminal_tool_layout(
    state: &AppState,
    request: Request<pb::SetTerminalToolLayoutRequest>,
) -> Result<Response<pb::SetTerminalToolLayoutResponse>, Status> {
    let request = request.into_inner();
    let command = terminal_layouts::set_terminal_tool_layout::SetTerminalToolLayout {
        tool: decode_tool(request.tool).ok_or_else(|| invalid_argument("tool"))?,
        layout: request.terminal_layout_id.map(layout_id).transpose()?,
    };
    let mut connection = acquire_database_connection(&state.database).await?;
    set_terminal_tool_layout::execute(command, &mut connection)
        .await
        .map_err(setup_error)?;
    Ok(Response::new(pb::SetTerminalToolLayoutResponse {}))
}

pub(super) async fn list_terminal_keybars(
    state: &AppState,
    request: Request<pb::ListTerminalKeybarsRequest>,
) -> Result<Response<pb::ListTerminalKeybarsResponse>, Status> {
    let request = request.into_inner();
    let _ = request;
    let query = terminal_layouts::list_terminal_keybars::ListTerminalKeybars;
    let mut connection = acquire_database_connection(&state.database).await?;
    let result = list_terminal_keybars::execute(query, &mut connection)
        .await
        .map_err(setup_error)?;
    Ok(Response::new(pb::ListTerminalKeybarsResponse {
        keybars: result.iter().map(Into::into).collect(),
    }))
}

pub(super) async fn list_command_palette_root_menus(
    state: &AppState,
    request: Request<pb::ListCommandPaletteRootMenusRequest>,
) -> Result<Response<pb::ListCommandPaletteRootMenusResponse>, Status> {
    let request = request.into_inner();
    let _ = request;
    let query = terminal_layouts::list_cmd_palette_root_menus::ListCmdPaletteRootMenus;
    let mut connection = acquire_database_connection(&state.database).await?;
    let result = list_cmd_palette_root_menus::execute(query, &mut connection)
        .await
        .map_err(setup_error)?;
    Ok(Response::new(pb::ListCommandPaletteRootMenusResponse {
        menus: result.iter().map(Into::into).collect(),
    }))
}

pub(super) async fn create_terminal_keybar(
    state: &AppState,
    request: Request<pb::CreateTerminalKeybarRequest>,
) -> Result<Response<pb::CreateTerminalKeybarResponse>, Status> {
    let request = request.into_inner();

    let command = terminal_actions::create_terminal_keybar::CreateTerminalKeybar {
        title: mimux_models::terminal_keybar::TerminalKeybarTitle::try_new(request.title)
            .map_err(|_| invalid_argument("title"))?,
        configuration: decode_terminal_keybar_configuration(request.actions)
            .map_err(|_| invalid_argument("actions"))?,
    };
    let mut connection = acquire_database_connection(&state.database).await?;
    let result = create_terminal_keybar::execute(command, &mut connection)
        .await
        .map_err(super::replace_terminal_keybar_status)?;
    Ok(Response::new(pb::CreateTerminalKeybarResponse {
        terminal_keybar_id: *result.as_ref(),
    }))
}

pub(super) async fn delete_terminal_keybar(
    state: &AppState,
    request: Request<pb::DeleteTerminalKeybarRequest>,
) -> Result<Response<pb::DeleteTerminalKeybarResponse>, Status> {
    let request = request.into_inner();

    let command = terminal_actions::delete_terminal_keybar::DeleteTerminalKeybar {
        id: TerminalKeybarId::try_new(request.terminal_keybar_id)
            .map_err(|_| invalid_argument("terminal_keybar_id"))?,
    };
    let mut connection = acquire_database_connection(&state.database).await?;
    delete_terminal_keybar::execute(command, &mut connection)
        .await
        .map_err(setup_error)?;
    Ok(Response::new(pb::DeleteTerminalKeybarResponse {}))
}

pub(super) async fn create_command_palette_menu_graph(
    state: &AppState,
    request: Request<pb::CreateCommandPaletteMenuGraphRequest>,
) -> Result<Response<pb::CreateCommandPaletteMenuGraphResponse>, Status> {
    let request = request.into_inner();
    let graph = request.graph.ok_or_else(|| invalid_argument("graph"))?;
    let command = terminal_actions::create_cmd_palette_menu_graph::CreateCmdPaletteMenuGraph {
        graph: decode_command_palette_graph(graph.root_command_palette_menu_id, graph.menus)
            .map_err(|_| invalid_argument("graph"))?,
    };
    let mut connection = acquire_database_connection(&state.database).await?;
    let result = create_cmd_palette_menu_graph::execute(command, &mut connection)
        .await
        .map_err(super::replace_command_palette_menu_graph_status)?;
    Ok(Response::new(pb::CreateCommandPaletteMenuGraphResponse {
        cmd_palette_menu_id: *result.as_ref(),
    }))
}

pub(super) async fn delete_command_palette_menu_graph(
    state: &AppState,
    request: Request<pb::DeleteCommandPaletteMenuGraphRequest>,
) -> Result<Response<pb::DeleteCommandPaletteMenuGraphResponse>, Status> {
    let request = request.into_inner();

    let command = terminal_actions::delete_cmd_palette_menu_graph::DeleteCmdPaletteMenuGraph {
        id: CmdPaletteMenuId::try_new(request.cmd_palette_menu_id)
            .map_err(|_| invalid_argument("cmd_palette_menu_id"))?,
    };
    let mut connection = acquire_database_connection(&state.database).await?;
    delete_cmd_palette_menu_graph::execute(command, &mut connection)
        .await
        .map_err(setup_error)?;
    Ok(Response::new(pb::DeleteCommandPaletteMenuGraphResponse {}))
}
