mod controls;
mod layouts;
use mimux_application::terminal_actions::{
    create_terminal_action::{self, CreateTerminalActionError},
    delete_terminal_action::{self, DeleteTerminalActionError},
    get_cmd_palette_menu_graph::{self, GetCmdPaletteMenuGraphError},
    get_terminal_action_placements::{self, GetTerminalActionPlacementsError},
    get_terminal_actions::{self, GetTerminalActionsError},
    get_terminal_keybar::{self, GetTerminalKeybarError},
    replace_cmd_palette_menu_graph::{self, ReplaceCmdPaletteMenuGraphError},
    replace_terminal_action_placements::{self, ReplaceTerminalActionPlacementsError},
    replace_terminal_keybar::{self, ReplaceTerminalKeybarError},
    update_terminal_action::{self, UpdateTerminalActionError},
};
use mimux_models::{
    CmdPaletteMenuId, TerminalActionConfiguration, TerminalActionId,
    terminal_keybar::{TerminalKeybarId, TerminalKeybarTitle},
};
use mimux_wire::{
    decode_command_palette_graph, decode_terminal_keybar_configuration,
    pb::{
        CreateTerminalActionRequest, CreateTerminalActionResponse, DeleteTerminalActionRequest,
        DeleteTerminalActionResponse, ErrorDetail, ErrorReason, GetCommandPaletteMenuGraphRequest,
        GetCommandPaletteMenuGraphResponse, GetTerminalActionPlacementsRequest,
        GetTerminalActionPlacementsResponse, GetTerminalKeybarRequest, GetTerminalKeybarResponse,
        ListTerminalActionsRequest, ListTerminalActionsResponse,
        ReplaceCommandPaletteMenuGraphRequest, ReplaceCommandPaletteMenuGraphResponse,
        ReplaceTerminalActionPlacementsRequest, ReplaceTerminalActionPlacementsResponse,
        ReplaceTerminalKeybarRequest, ReplaceTerminalKeybarResponse, UpdateTerminalActionRequest,
        UpdateTerminalActionResponse, terminal_action_service_server::TerminalActionService,
    },
};
use tonic::{Code, Request, Response, Status};

use crate::{
    grpc::{acquire_database_connection, error_detail, invalid_argument, logged_status, status},
    state::{AppState, CommittedChange},
};

#[derive(Clone)]
pub(super) struct TerminalActionApi {
    state: AppState,
}

impl TerminalActionApi {
    pub(super) const fn new(state: AppState) -> Self {
        Self { state }
    }

    fn publish_terminal_configuration_change(&self) {
        self.state
            .committed_changes
            .publish(CommittedChange::TerminalConfiguration);
    }
}

#[tonic::async_trait]
impl TerminalActionService for TerminalActionApi {
    async fn list_terminal_control_appearances(
        &self,
        request: Request<mimux_wire::pb::ListTerminalControlAppearancesRequest>,
    ) -> Result<Response<mimux_wire::pb::ListTerminalControlAppearancesResponse>, Status> {
        controls::list_terminal_control_appearances(&self.state, request).await
    }
    async fn update_terminal_control_appearance(
        &self,
        request: Request<mimux_wire::pb::UpdateTerminalControlAppearanceRequest>,
    ) -> Result<Response<mimux_wire::pb::UpdateTerminalControlAppearanceResponse>, Status> {
        let response = controls::update_terminal_control_appearance(&self.state, request).await?;
        self.publish_terminal_configuration_change();
        Ok(response)
    }
    async fn list_terminal_controls(
        &self,
        request: Request<mimux_wire::pb::ListTerminalControlsRequest>,
    ) -> Result<Response<mimux_wire::pb::ListTerminalControlsResponse>, Status> {
        controls::list_terminal_controls(&self.state, request).await
    }
    async fn create_terminal_controls(
        &self,
        request: Request<mimux_wire::pb::CreateTerminalControlsRequest>,
    ) -> Result<Response<mimux_wire::pb::CreateTerminalControlsResponse>, Status> {
        let response = controls::create_terminal_controls(&self.state, request).await?;
        self.publish_terminal_configuration_change();
        Ok(response)
    }
    async fn update_terminal_controls(
        &self,
        request: Request<mimux_wire::pb::UpdateTerminalControlsRequest>,
    ) -> Result<Response<mimux_wire::pb::UpdateTerminalControlsResponse>, Status> {
        let response = controls::update_terminal_controls(&self.state, request).await?;
        self.publish_terminal_configuration_change();
        Ok(response)
    }
    async fn delete_terminal_controls(
        &self,
        request: Request<mimux_wire::pb::DeleteTerminalControlsRequest>,
    ) -> Result<Response<mimux_wire::pb::DeleteTerminalControlsResponse>, Status> {
        let response = controls::delete_terminal_controls(&self.state, request).await?;
        self.publish_terminal_configuration_change();
        Ok(response)
    }
    async fn list_terminal_actions(
        &self,
        _: Request<ListTerminalActionsRequest>,
    ) -> Result<Response<ListTerminalActionsResponse>, Status> {
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let actions = get_terminal_actions::execute(
            get_terminal_actions::GetTerminalActions,
            &mut connection,
        )
        .await
        .map_err(list_actions_status)?;
        Ok(Response::new(ListTerminalActionsResponse {
            actions: actions.iter().map(Into::into).collect(),
        }))
    }

    async fn create_terminal_action(
        &self,
        request: Request<CreateTerminalActionRequest>,
    ) -> Result<Response<CreateTerminalActionResponse>, Status> {
        let configuration = decode_configuration(request.into_inner().configuration)?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let action_id = create_terminal_action::execute(
            create_terminal_action::CreateTerminalAction { configuration },
            &mut connection,
        )
        .await
        .map_err(create_action_status)?;
        self.publish_terminal_configuration_change();
        Ok(Response::new(CreateTerminalActionResponse {
            terminal_action_id: *action_id.as_ref(),
        }))
    }

    async fn update_terminal_action(
        &self,
        request: Request<UpdateTerminalActionRequest>,
    ) -> Result<Response<UpdateTerminalActionResponse>, Status> {
        let request = request.into_inner();
        let action_id = decode_action_id(request.terminal_action_id)?;
        let configuration = decode_configuration(request.configuration)?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        update_terminal_action::execute(
            update_terminal_action::UpdateTerminalAction {
                terminal_action_id: action_id,
                configuration,
                configuration_observed: request
                    .configuration_observed
                    .map(|configuration| decode_configuration(Some(configuration)))
                    .transpose()?,
            },
            &mut connection,
        )
        .await
        .map_err(update_action_status)?;
        self.publish_terminal_configuration_change();
        Ok(Response::new(UpdateTerminalActionResponse {}))
    }

    async fn delete_terminal_action(
        &self,
        request: Request<DeleteTerminalActionRequest>,
    ) -> Result<Response<DeleteTerminalActionResponse>, Status> {
        let action_id = decode_action_id(request.into_inner().terminal_action_id)?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        delete_terminal_action::execute(
            delete_terminal_action::DeleteTerminalAction {
                terminal_action_id: action_id,
            },
            &mut connection,
        )
        .await
        .map_err(delete_action_status)?;
        self.publish_terminal_configuration_change();
        Ok(Response::new(DeleteTerminalActionResponse {}))
    }

    async fn get_terminal_action_placements(
        &self,
        request: Request<GetTerminalActionPlacementsRequest>,
    ) -> Result<Response<GetTerminalActionPlacementsResponse>, Status> {
        let action_id = decode_action_id(request.into_inner().terminal_action_id)?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let profiles = get_terminal_action_placements::execute(
            get_terminal_action_placements::GetTerminalActionPlacements {
                terminal_action_id: action_id,
            },
            &mut connection,
        )
        .await
        .map_err(get_action_placements_status)?;
        Ok(Response::new(GetTerminalActionPlacementsResponse {
            placements: Some((&profiles).into()),
        }))
    }

    async fn replace_terminal_action_placements(
        &self,
        request: Request<ReplaceTerminalActionPlacementsRequest>,
    ) -> Result<Response<ReplaceTerminalActionPlacementsResponse>, Status> {
        let request = request.into_inner();
        let action_id = decode_action_id(request.terminal_action_id)?;
        let placement = request
            .placement
            .ok_or_else(invalid_placement_configuration)?
            .try_into()
            .map_err(|_| invalid_placement_configuration())?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        replace_terminal_action_placements::execute(
            replace_terminal_action_placements::ReplaceTerminalActionPlacements {
                terminal_action_id: action_id,
                placement,
            },
            &mut connection,
        )
        .await
        .map_err(replace_action_placements_status)?;
        self.publish_terminal_configuration_change();
        Ok(Response::new(ReplaceTerminalActionPlacementsResponse {}))
    }

    async fn get_command_palette_menu_graph(
        &self,
        request: Request<GetCommandPaletteMenuGraphRequest>,
    ) -> Result<Response<GetCommandPaletteMenuGraphResponse>, Status> {
        let root_cmd_palette_menu_id =
            CmdPaletteMenuId::try_new(request.into_inner().cmd_palette_menu_id)
                .map_err(|_| invalid_argument("cmd_palette_menu_id"))?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let command_palette = get_cmd_palette_menu_graph::execute(
            get_cmd_palette_menu_graph::GetCmdPaletteMenuGraph {
                root_cmd_palette_menu_id,
            },
            &mut connection,
        )
        .await
        .map_err(get_command_palette_menu_graph_status)?;
        Ok(Response::new(GetCommandPaletteMenuGraphResponse {
            command_palette: Some((&command_palette).into()),
        }))
    }

    async fn replace_command_palette_menu_graph(
        &self,
        request: Request<ReplaceCommandPaletteMenuGraphRequest>,
    ) -> Result<Response<ReplaceCommandPaletteMenuGraphResponse>, Status> {
        let request = request.into_inner();
        let root_cmd_palette_menu_id = CmdPaletteMenuId::try_new(request.cmd_palette_menu_id)
            .map_err(|_| invalid_argument("cmd_palette_menu_id"))?;
        let graph =
            decode_command_palette_graph(request.root_command_palette_menu_id, request.menus)
                .map_err(|_| {
                    status(
                        Code::InvalidArgument,
                        "command palette menu graph configuration is invalid",
                        error_detail(ErrorReason::CommandPaletteInvalidConfiguration),
                    )
                })?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        replace_cmd_palette_menu_graph::execute(
            replace_cmd_palette_menu_graph::ReplaceCmdPaletteMenuGraph {
                root_cmd_palette_menu_id,
                graph,
            },
            &mut connection,
        )
        .await
        .map_err(replace_command_palette_menu_graph_status)?;
        self.publish_terminal_configuration_change();
        Ok(Response::new(ReplaceCommandPaletteMenuGraphResponse {}))
    }

    async fn get_terminal_keybar(
        &self,
        request: Request<GetTerminalKeybarRequest>,
    ) -> Result<Response<GetTerminalKeybarResponse>, Status> {
        let terminal_keybar_id = TerminalKeybarId::try_new(request.into_inner().terminal_keybar_id)
            .map_err(|_| invalid_argument("terminal_keybar_id"))?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let keybar = get_terminal_keybar::execute(
            get_terminal_keybar::GetTerminalKeybar { terminal_keybar_id },
            &mut connection,
        )
        .await
        .map_err(get_terminal_keybar_status)?;
        Ok(Response::new(GetTerminalKeybarResponse {
            keybar: Some((&keybar).into()),
        }))
    }

    async fn replace_terminal_keybar(
        &self,
        request: Request<ReplaceTerminalKeybarRequest>,
    ) -> Result<Response<ReplaceTerminalKeybarResponse>, Status> {
        let request = request.into_inner();
        let terminal_keybar_id = TerminalKeybarId::try_new(request.terminal_keybar_id)
            .map_err(|_| invalid_argument("terminal_keybar_id"))?;
        let title = request
            .title
            .map(TerminalKeybarTitle::try_new)
            .transpose()
            .map_err(|_| invalid_argument("title"))?;
        let configuration =
            decode_terminal_keybar_configuration(request.actions).map_err(|_| {
                status(
                    Code::InvalidArgument,
                    "terminal keybar configuration is invalid",
                    error_detail(ErrorReason::CommandPaletteInvalidConfiguration),
                )
            })?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        replace_terminal_keybar::execute(
            replace_terminal_keybar::ReplaceTerminalKeybar {
                terminal_keybar_id,
                title,
                configuration,
            },
            &mut connection,
        )
        .await
        .map_err(replace_terminal_keybar_status)?;
        self.publish_terminal_configuration_change();
        Ok(Response::new(ReplaceTerminalKeybarResponse {}))
    }
    async fn get_terminal_layouts(
        &self,
        request: Request<mimux_wire::pb::GetTerminalLayoutsRequest>,
    ) -> Result<Response<mimux_wire::pb::GetTerminalLayoutsResponse>, Status> {
        layouts::get_terminal_layouts(&self.state, request).await
    }

    async fn create_terminal_layout(
        &self,
        request: Request<mimux_wire::pb::CreateTerminalLayoutRequest>,
    ) -> Result<Response<mimux_wire::pb::CreateTerminalLayoutResponse>, Status> {
        let response = layouts::create_terminal_layout(&self.state, request).await?;
        self.publish_terminal_configuration_change();
        Ok(response)
    }

    async fn update_terminal_layout(
        &self,
        request: Request<mimux_wire::pb::UpdateTerminalLayoutRequest>,
    ) -> Result<Response<mimux_wire::pb::UpdateTerminalLayoutResponse>, Status> {
        let response = layouts::update_terminal_layout(&self.state, request).await?;
        self.publish_terminal_configuration_change();
        Ok(response)
    }

    async fn delete_terminal_layout(
        &self,
        request: Request<mimux_wire::pb::DeleteTerminalLayoutRequest>,
    ) -> Result<Response<mimux_wire::pb::DeleteTerminalLayoutResponse>, Status> {
        let response = layouts::delete_terminal_layout(&self.state, request).await?;
        self.publish_terminal_configuration_change();
        // Deletion restores inheritance for every project and profile that selected the layout.
        self.state
            .committed_changes
            .publish(CommittedChange::ProjectCatalog);
        self.state
            .committed_changes
            .publish(CommittedChange::ProfileSettings);
        Ok(response)
    }

    async fn set_default_terminal_layout(
        &self,
        request: Request<mimux_wire::pb::SetDefaultTerminalLayoutRequest>,
    ) -> Result<Response<mimux_wire::pb::SetDefaultTerminalLayoutResponse>, Status> {
        let response = layouts::set_default_terminal_layout(&self.state, request).await?;
        self.publish_terminal_configuration_change();
        Ok(response)
    }

    async fn set_terminal_tool_layout(
        &self,
        request: Request<mimux_wire::pb::SetTerminalToolLayoutRequest>,
    ) -> Result<Response<mimux_wire::pb::SetTerminalToolLayoutResponse>, Status> {
        let response = layouts::set_terminal_tool_layout(&self.state, request).await?;
        self.publish_terminal_configuration_change();
        Ok(response)
    }

    async fn list_terminal_keybars(
        &self,
        request: Request<mimux_wire::pb::ListTerminalKeybarsRequest>,
    ) -> Result<Response<mimux_wire::pb::ListTerminalKeybarsResponse>, Status> {
        layouts::list_terminal_keybars(&self.state, request).await
    }

    async fn list_command_palette_root_menus(
        &self,
        request: Request<mimux_wire::pb::ListCommandPaletteRootMenusRequest>,
    ) -> Result<Response<mimux_wire::pb::ListCommandPaletteRootMenusResponse>, Status> {
        layouts::list_command_palette_root_menus(&self.state, request).await
    }

    async fn create_terminal_keybar(
        &self,
        request: Request<mimux_wire::pb::CreateTerminalKeybarRequest>,
    ) -> Result<Response<mimux_wire::pb::CreateTerminalKeybarResponse>, Status> {
        let response = layouts::create_terminal_keybar(&self.state, request).await?;
        self.publish_terminal_configuration_change();
        Ok(response)
    }

    async fn delete_terminal_keybar(
        &self,
        request: Request<mimux_wire::pb::DeleteTerminalKeybarRequest>,
    ) -> Result<Response<mimux_wire::pb::DeleteTerminalKeybarResponse>, Status> {
        let response = layouts::delete_terminal_keybar(&self.state, request).await?;
        self.publish_terminal_configuration_change();
        Ok(response)
    }

    async fn create_command_palette_menu_graph(
        &self,
        request: Request<mimux_wire::pb::CreateCommandPaletteMenuGraphRequest>,
    ) -> Result<Response<mimux_wire::pb::CreateCommandPaletteMenuGraphResponse>, Status> {
        let response = layouts::create_command_palette_menu_graph(&self.state, request).await?;
        self.publish_terminal_configuration_change();
        Ok(response)
    }

    async fn delete_command_palette_menu_graph(
        &self,
        request: Request<mimux_wire::pb::DeleteCommandPaletteMenuGraphRequest>,
    ) -> Result<Response<mimux_wire::pb::DeleteCommandPaletteMenuGraphResponse>, Status> {
        let response = layouts::delete_command_palette_menu_graph(&self.state, request).await?;
        self.publish_terminal_configuration_change();
        Ok(response)
    }
}

fn decode_configuration(
    configuration: Option<mimux_wire::pb::TerminalActionConfiguration>,
) -> Result<TerminalActionConfiguration, Status> {
    configuration
        .ok_or_else(|| invalid_definition("configuration is required"))?
        .try_into()
        .map_err(|_| invalid_definition("configuration is invalid"))
}

fn decode_action_id(value: i64) -> Result<TerminalActionId, Status> {
    TerminalActionId::try_new(value).map_err(|_| invalid_argument("terminal_action_id"))
}

fn invalid_definition(message: &'static str) -> Status {
    status(
        Code::InvalidArgument,
        message,
        error_detail(ErrorReason::TerminalActionInvalidDefinition),
    )
}

fn list_actions_status(error: GetTerminalActionsError) -> Status {
    match error {
        GetTerminalActionsError::Unexpected(error) => logged_status(
            "listing terminal actions failed",
            &error,
            Code::Internal,
            "terminal actions could not be loaded",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn create_action_status(error: CreateTerminalActionError) -> Status {
    match error {
        CreateTerminalActionError::BuiltInDefinition => {
            invalid_argument("configuration.definition.built_in")
        }
        CreateTerminalActionError::AlreadyExists(label) => status(
            Code::AlreadyExists,
            "terminal action already exists",
            ErrorDetail {
                label: Some(label.to_string()),
                ..error_detail(ErrorReason::TerminalActionAlreadyExists)
            },
        ),
        CreateTerminalActionError::LimitReached => status(
            Code::ResourceExhausted,
            "terminal action limit was reached",
            error_detail(ErrorReason::TerminalActionLimitReached),
        ),
        CreateTerminalActionError::Unexpected(error) => logged_status(
            "creating terminal action failed",
            &error,
            Code::Internal,
            "terminal action could not be created",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn update_action_status(error: UpdateTerminalActionError) -> Status {
    match error {
        UpdateTerminalActionError::BuiltInDefinition => status(
            Code::FailedPrecondition,
            "built-in definitions cannot be changed",
            error_detail(ErrorReason::InvalidArgument),
        ),
        UpdateTerminalActionError::Conflict => status(
            Code::Aborted,
            "terminal action changed",
            error_detail(ErrorReason::TerminalActionConflict),
        ),
        UpdateTerminalActionError::NotFound(action_id) => action_not_found(action_id),
        UpdateTerminalActionError::AlreadyExists(label) => status(
            Code::AlreadyExists,
            "terminal action already exists",
            ErrorDetail {
                label: Some(label.to_string()),
                ..error_detail(ErrorReason::TerminalActionAlreadyExists)
            },
        ),
        UpdateTerminalActionError::Unexpected(error) => logged_status(
            "updating terminal action failed",
            &error,
            Code::Internal,
            "terminal action could not be updated",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn delete_action_status(error: DeleteTerminalActionError) -> Status {
    match error {
        DeleteTerminalActionError::NotFound(action_id) => action_not_found(action_id),
        DeleteTerminalActionError::InUse(action_id) => status(
            Code::FailedPrecondition,
            "terminal action is in use",
            ErrorDetail {
                terminal_action_id: Some(*action_id.as_ref()),
                ..error_detail(ErrorReason::TerminalActionInUse)
            },
        ),
        DeleteTerminalActionError::Unexpected(error) => logged_status(
            "deleting terminal action failed",
            &error,
            Code::Internal,
            "terminal action could not be deleted",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn get_action_placements_status(error: GetTerminalActionPlacementsError) -> Status {
    match error {
        GetTerminalActionPlacementsError::NotFound(action_id) => action_not_found(action_id),
        GetTerminalActionPlacementsError::Unexpected(error) => logged_status(
            "loading terminal action placements failed",
            &error,
            Code::Internal,
            "terminal action placements could not be loaded",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn replace_action_placements_status(error: ReplaceTerminalActionPlacementsError) -> Status {
    match error {
        ReplaceTerminalActionPlacementsError::ActionNotFound(action_id) => {
            action_not_found(action_id)
        }
        ReplaceTerminalActionPlacementsError::InvalidConfiguration(_) => {
            invalid_placement_configuration()
        }
        ReplaceTerminalActionPlacementsError::Unexpected(error) => logged_status(
            "replacing terminal action placements failed",
            &error,
            Code::Internal,
            "terminal action placements could not be saved",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn invalid_placement_configuration() -> Status {
    status(
        Code::FailedPrecondition,
        "terminal action placements are invalid",
        error_detail(ErrorReason::CommandPaletteInvalidConfiguration),
    )
}

fn get_command_palette_menu_graph_status(error: GetCmdPaletteMenuGraphError) -> Status {
    match error {
        GetCmdPaletteMenuGraphError::MenuNotFound(_) => status(
            Code::NotFound,
            "terminal setup was not found",
            error_detail(ErrorReason::NotFound),
        ),
        GetCmdPaletteMenuGraphError::Unexpected(error) => logged_status(
            "loading command palette menu graph failed",
            &error,
            Code::Internal,
            "command palette menu graph could not be loaded",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn replace_command_palette_menu_graph_status(error: ReplaceCmdPaletteMenuGraphError) -> Status {
    match error {
        ReplaceCmdPaletteMenuGraphError::MenuNotFound(_) => status(
            Code::NotFound,
            "terminal setup was not found",
            error_detail(ErrorReason::NotFound),
        ),
        ReplaceCmdPaletteMenuGraphError::TerminalActionNotFound(action_id) => {
            action_not_found(action_id)
        }
        ReplaceCmdPaletteMenuGraphError::LimitReached => status(
            Code::ResourceExhausted,
            "terminal setup limit reached",
            error_detail(ErrorReason::TerminalSetupLimitReached),
        ),
        ReplaceCmdPaletteMenuGraphError::Unexpected(error) => logged_status(
            "replacing command palette menu graph failed",
            &error,
            Code::Internal,
            "command palette menu graph could not be replaced",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn get_terminal_keybar_status(error: GetTerminalKeybarError) -> Status {
    match error {
        GetTerminalKeybarError::KeybarNotFound(_) => status(
            Code::NotFound,
            "terminal setup was not found",
            error_detail(ErrorReason::NotFound),
        ),
        GetTerminalKeybarError::Unexpected(error) => logged_status(
            "loading terminal keybar failed",
            &error,
            Code::Internal,
            "terminal keybar could not be loaded",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn replace_terminal_keybar_status(error: ReplaceTerminalKeybarError) -> Status {
    match error {
        ReplaceTerminalKeybarError::KeybarNotFound(_) => status(
            Code::NotFound,
            "terminal setup was not found",
            error_detail(ErrorReason::NotFound),
        ),
        ReplaceTerminalKeybarError::TerminalActionNotFound(action_id) => {
            action_not_found(action_id)
        }
        ReplaceTerminalKeybarError::LimitReached => status(
            Code::ResourceExhausted,
            "terminal setup limit reached",
            error_detail(ErrorReason::TerminalSetupLimitReached),
        ),
        ReplaceTerminalKeybarError::Unexpected(error) => logged_status(
            "replacing terminal keybar failed",
            &error,
            Code::Internal,
            "terminal keybar could not be replaced",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn action_not_found(action_id: TerminalActionId) -> Status {
    status(
        Code::NotFound,
        "terminal action was not found",
        ErrorDetail {
            terminal_action_id: Some(*action_id.as_ref()),
            ..error_detail(ErrorReason::TerminalActionNotFound)
        },
    )
}
