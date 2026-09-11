use mimux_application::cmd_palette_actions::{
    create_cmd_palette_action::{self, CreateCmdPaletteActionError},
    delete_cmd_palette_action::{self, DeleteCmdPaletteActionError},
    get_cmd_palette_action_placements::{self, GetCmdPaletteActionPlacementsError},
    get_cmd_palette_actions::{self, GetCmdPaletteActionsError},
    get_profile_cmd_palette::{self, GetProfileCmdPaletteError},
    get_profile_keybar::{self, GetProfileKeybarError},
    replace_cmd_palette_action_placements::{self, ReplaceCmdPaletteActionPlacementsError},
    replace_profile_cmd_palette::{self, ReplaceProfileCmdPaletteError},
    replace_profile_keybar::{self, ReplaceProfileKeybarError},
    update_cmd_palette_action::{self, UpdateCmdPaletteActionError},
};
use mimux_models::{CmdPaletteActionConfiguration, CmdPaletteActionId, ProfileId};
use mimux_wire::{
    decode_command_palette_graph, decode_profile_keybar_configuration,
    pb::{
        CreateCommandPaletteActionRequest, CreateCommandPaletteActionResponse,
        DeleteCommandPaletteActionRequest, DeleteCommandPaletteActionResponse, ErrorDetail,
        ErrorReason, GetCommandPaletteActionPlacementsRequest,
        GetCommandPaletteActionPlacementsResponse, GetProfileCommandPaletteRequest,
        GetProfileCommandPaletteResponse, GetProfileKeybarRequest, GetProfileKeybarResponse,
        ListCommandPaletteActionsRequest, ListCommandPaletteActionsResponse,
        ReplaceCommandPaletteActionPlacementsRequest,
        ReplaceCommandPaletteActionPlacementsResponse, ReplaceProfileCommandPaletteRequest,
        ReplaceProfileCommandPaletteResponse, ReplaceProfileKeybarRequest,
        ReplaceProfileKeybarResponse, UpdateCommandPaletteActionRequest,
        UpdateCommandPaletteActionResponse, command_palette_service_server::CommandPaletteService,
    },
};
use tonic::{Code, Request, Response, Status};

use crate::{
    grpc::{
        acquire_database_connection, decode_profile_id, error_detail, invalid_argument,
        logged_status, profile_not_found, status,
    },
    state::AppState,
};

#[derive(Clone)]
pub(super) struct CommandPaletteApi {
    state: AppState,
}

impl CommandPaletteApi {
    pub(super) const fn new(state: AppState) -> Self {
        Self { state }
    }
}

#[tonic::async_trait]
impl CommandPaletteService for CommandPaletteApi {
    async fn list_command_palette_actions(
        &self,
        _: Request<ListCommandPaletteActionsRequest>,
    ) -> Result<Response<ListCommandPaletteActionsResponse>, Status> {
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let actions = get_cmd_palette_actions::execute(
            get_cmd_palette_actions::GetCmdPaletteActions,
            &mut connection,
        )
        .await
        .map_err(list_actions_status)?;
        Ok(Response::new(ListCommandPaletteActionsResponse {
            actions: actions.iter().map(Into::into).collect(),
        }))
    }

    async fn create_command_palette_action(
        &self,
        request: Request<CreateCommandPaletteActionRequest>,
    ) -> Result<Response<CreateCommandPaletteActionResponse>, Status> {
        let configuration = decode_configuration(request.into_inner().configuration)?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let action_id = create_cmd_palette_action::execute(
            create_cmd_palette_action::CreateCmdPaletteAction { configuration },
            &mut connection,
        )
        .await
        .map_err(create_action_status)?;
        Ok(Response::new(CreateCommandPaletteActionResponse {
            command_palette_action_id: *action_id.as_ref(),
        }))
    }

    async fn update_command_palette_action(
        &self,
        request: Request<UpdateCommandPaletteActionRequest>,
    ) -> Result<Response<UpdateCommandPaletteActionResponse>, Status> {
        let request = request.into_inner();
        let action_id = decode_action_id(request.command_palette_action_id)?;
        let configuration = decode_configuration(request.configuration)?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        update_cmd_palette_action::execute(
            update_cmd_palette_action::UpdateCmdPaletteAction {
                cmd_palette_action_id: action_id,
                configuration,
            },
            &mut connection,
        )
        .await
        .map_err(update_action_status)?;
        Ok(Response::new(UpdateCommandPaletteActionResponse {}))
    }

    async fn delete_command_palette_action(
        &self,
        request: Request<DeleteCommandPaletteActionRequest>,
    ) -> Result<Response<DeleteCommandPaletteActionResponse>, Status> {
        let action_id = decode_action_id(request.into_inner().command_palette_action_id)?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        delete_cmd_palette_action::execute(
            delete_cmd_palette_action::DeleteCmdPaletteAction {
                cmd_palette_action_id: action_id,
            },
            &mut connection,
        )
        .await
        .map_err(delete_action_status)?;
        Ok(Response::new(DeleteCommandPaletteActionResponse {}))
    }

    async fn get_command_palette_action_placements(
        &self,
        request: Request<GetCommandPaletteActionPlacementsRequest>,
    ) -> Result<Response<GetCommandPaletteActionPlacementsResponse>, Status> {
        let action_id = decode_action_id(request.into_inner().command_palette_action_id)?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let profiles = get_cmd_palette_action_placements::execute(
            get_cmd_palette_action_placements::GetCmdPaletteActionPlacements {
                cmd_palette_action_id: action_id,
            },
            &mut connection,
        )
        .await
        .map_err(get_action_placements_status)?;
        Ok(Response::new(GetCommandPaletteActionPlacementsResponse {
            profiles: profiles.iter().map(Into::into).collect(),
        }))
    }

    async fn replace_command_palette_action_placements(
        &self,
        request: Request<ReplaceCommandPaletteActionPlacementsRequest>,
    ) -> Result<Response<ReplaceCommandPaletteActionPlacementsResponse>, Status> {
        let request = request.into_inner();
        let action_id = decode_action_id(request.command_palette_action_id)?;
        let placements = request
            .placements
            .into_iter()
            .map(TryInto::try_into)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| invalid_placement_configuration(None))?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        replace_cmd_palette_action_placements::execute(
            replace_cmd_palette_action_placements::ReplaceCmdPaletteActionPlacements {
                cmd_palette_action_id: action_id,
                placements,
            },
            &mut connection,
        )
        .await
        .map_err(replace_action_placements_status)?;
        Ok(Response::new(
            ReplaceCommandPaletteActionPlacementsResponse {},
        ))
    }

    async fn get_profile_command_palette(
        &self,
        request: Request<GetProfileCommandPaletteRequest>,
    ) -> Result<Response<GetProfileCommandPaletteResponse>, Status> {
        let profile_id = decode_profile_id(request.into_inner().profile_id)?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let command_palette = get_profile_cmd_palette::execute(
            get_profile_cmd_palette::GetProfileCmdPalette { profile_id },
            &mut connection,
        )
        .await
        .map_err(get_profile_command_palette_status)?;
        Ok(Response::new(GetProfileCommandPaletteResponse {
            command_palette: Some((&command_palette).into()),
        }))
    }

    async fn replace_profile_command_palette(
        &self,
        request: Request<ReplaceProfileCommandPaletteRequest>,
    ) -> Result<Response<ReplaceProfileCommandPaletteResponse>, Status> {
        let request = request.into_inner();
        let profile_id = decode_profile_id(request.profile_id)?;
        let graph =
            decode_command_palette_graph(request.root_command_palette_menu_id, request.menus)
                .map_err(|_| {
                    status(
                        Code::InvalidArgument,
                        "profile command palette configuration is invalid",
                        error_detail(ErrorReason::CommandPaletteInvalidConfiguration),
                    )
                })?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        replace_profile_cmd_palette::execute(
            replace_profile_cmd_palette::ReplaceProfileCmdPalette { profile_id, graph },
            &mut connection,
        )
        .await
        .map_err(replace_profile_command_palette_status)?;
        Ok(Response::new(ReplaceProfileCommandPaletteResponse {}))
    }

    async fn get_profile_keybar(
        &self,
        request: Request<GetProfileKeybarRequest>,
    ) -> Result<Response<GetProfileKeybarResponse>, Status> {
        let profile_id = decode_profile_id(request.into_inner().profile_id)?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let keybar = get_profile_keybar::execute(
            get_profile_keybar::GetProfileKeybar { profile_id },
            &mut connection,
        )
        .await
        .map_err(get_profile_keybar_status)?;
        Ok(Response::new(GetProfileKeybarResponse {
            keybar: Some((&keybar).into()),
        }))
    }

    async fn replace_profile_keybar(
        &self,
        request: Request<ReplaceProfileKeybarRequest>,
    ) -> Result<Response<ReplaceProfileKeybarResponse>, Status> {
        let request = request.into_inner();
        let profile_id = decode_profile_id(request.profile_id)?;
        let configuration = decode_profile_keybar_configuration(request.actions).map_err(|_| {
            status(
                Code::InvalidArgument,
                "profile keybar configuration is invalid",
                error_detail(ErrorReason::CommandPaletteInvalidConfiguration),
            )
        })?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        replace_profile_keybar::execute(
            replace_profile_keybar::ReplaceProfileKeybar {
                profile_id,
                configuration,
            },
            &mut connection,
        )
        .await
        .map_err(replace_profile_keybar_status)?;
        Ok(Response::new(ReplaceProfileKeybarResponse {}))
    }
}

fn decode_configuration(
    configuration: Option<mimux_wire::pb::CommandPaletteActionConfiguration>,
) -> Result<CmdPaletteActionConfiguration, Status> {
    configuration
        .ok_or_else(|| invalid_definition("configuration is required"))?
        .try_into()
        .map_err(|_| invalid_definition("configuration is invalid"))
}

fn decode_action_id(value: i64) -> Result<CmdPaletteActionId, Status> {
    CmdPaletteActionId::try_new(value).map_err(|_| invalid_argument("command_palette_action_id"))
}

fn invalid_definition(message: &'static str) -> Status {
    status(
        Code::InvalidArgument,
        message,
        error_detail(ErrorReason::CommandPaletteInvalidDefinition),
    )
}

fn list_actions_status(error: GetCmdPaletteActionsError) -> Status {
    match error {
        GetCmdPaletteActionsError::Unexpected(error) => logged_status(
            "listing command palette actions failed",
            &error,
            Code::Internal,
            "command palette actions could not be loaded",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn create_action_status(error: CreateCmdPaletteActionError) -> Status {
    match error {
        CreateCmdPaletteActionError::AlreadyExists(label) => status(
            Code::AlreadyExists,
            "command palette action already exists",
            ErrorDetail {
                label: Some(label.to_string()),
                ..error_detail(ErrorReason::CommandPaletteActionAlreadyExists)
            },
        ),
        CreateCmdPaletteActionError::LimitReached => status(
            Code::ResourceExhausted,
            "command palette action limit was reached",
            error_detail(ErrorReason::CommandPaletteActionLimitReached),
        ),
        CreateCmdPaletteActionError::Unexpected(error) => logged_status(
            "creating command palette action failed",
            &error,
            Code::Internal,
            "command palette action could not be created",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn update_action_status(error: UpdateCmdPaletteActionError) -> Status {
    match error {
        UpdateCmdPaletteActionError::NotFound(action_id) => action_not_found(action_id),
        UpdateCmdPaletteActionError::AlreadyExists(label) => status(
            Code::AlreadyExists,
            "command palette action already exists",
            ErrorDetail {
                label: Some(label.to_string()),
                ..error_detail(ErrorReason::CommandPaletteActionAlreadyExists)
            },
        ),
        UpdateCmdPaletteActionError::Unexpected(error) => logged_status(
            "updating command palette action failed",
            &error,
            Code::Internal,
            "command palette action could not be updated",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn delete_action_status(error: DeleteCmdPaletteActionError) -> Status {
    match error {
        DeleteCmdPaletteActionError::NotFound(action_id) => action_not_found(action_id),
        DeleteCmdPaletteActionError::InUse(action_id) => status(
            Code::FailedPrecondition,
            "command palette action is in use",
            ErrorDetail {
                command_palette_action_id: Some(*action_id.as_ref()),
                ..error_detail(ErrorReason::CommandPaletteActionInUse)
            },
        ),
        DeleteCmdPaletteActionError::Unexpected(error) => logged_status(
            "deleting command palette action failed",
            &error,
            Code::Internal,
            "command palette action could not be deleted",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn get_action_placements_status(error: GetCmdPaletteActionPlacementsError) -> Status {
    match error {
        GetCmdPaletteActionPlacementsError::NotFound(action_id) => action_not_found(action_id),
        GetCmdPaletteActionPlacementsError::Unexpected(error) => logged_status(
            "loading command palette action placements failed",
            &error,
            Code::Internal,
            "command palette action placements could not be loaded",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn replace_action_placements_status(error: ReplaceCmdPaletteActionPlacementsError) -> Status {
    match error {
        ReplaceCmdPaletteActionPlacementsError::ActionNotFound(action_id) => {
            action_not_found(action_id)
        }
        ReplaceCmdPaletteActionPlacementsError::ProfileNotFound(profile_id) => {
            profile_not_found(profile_id)
        }
        ReplaceCmdPaletteActionPlacementsError::InvalidConfiguration { profile_id, .. } => {
            invalid_placement_configuration(Some(profile_id))
        }
        ReplaceCmdPaletteActionPlacementsError::Unexpected(error) => logged_status(
            "replacing command palette action placements failed",
            &error,
            Code::Internal,
            "command palette action placements could not be saved",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn invalid_placement_configuration(profile_id: Option<ProfileId>) -> Status {
    status(
        Code::FailedPrecondition,
        "command palette action placements are invalid",
        ErrorDetail {
            profile_id: profile_id.map(|profile_id| *profile_id.as_ref()),
            ..error_detail(ErrorReason::CommandPaletteInvalidConfiguration)
        },
    )
}

fn get_profile_command_palette_status(error: GetProfileCmdPaletteError) -> Status {
    match error {
        GetProfileCmdPaletteError::ProfileNotFound(profile_id) => profile_not_found(profile_id),
        GetProfileCmdPaletteError::Unexpected(error) => logged_status(
            "loading profile command palette failed",
            &error,
            Code::Internal,
            "profile command palette could not be loaded",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn replace_profile_command_palette_status(error: ReplaceProfileCmdPaletteError) -> Status {
    match error {
        ReplaceProfileCmdPaletteError::ProfileNotFound(profile_id) => profile_not_found(profile_id),
        ReplaceProfileCmdPaletteError::CmdPaletteActionNotFound(action_id) => {
            action_not_found(action_id)
        }
        ReplaceProfileCmdPaletteError::Unexpected(error) => logged_status(
            "replacing profile command palette failed",
            &error,
            Code::Internal,
            "profile command palette could not be replaced",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn get_profile_keybar_status(error: GetProfileKeybarError) -> Status {
    match error {
        GetProfileKeybarError::ProfileNotFound(profile_id) => profile_not_found(profile_id),
        GetProfileKeybarError::Unexpected(error) => logged_status(
            "loading profile keybar failed",
            &error,
            Code::Internal,
            "profile keybar could not be loaded",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn replace_profile_keybar_status(error: ReplaceProfileKeybarError) -> Status {
    match error {
        ReplaceProfileKeybarError::ProfileNotFound(profile_id) => profile_not_found(profile_id),
        ReplaceProfileKeybarError::CmdPaletteActionNotFound(action_id) => {
            action_not_found(action_id)
        }
        ReplaceProfileKeybarError::Unexpected(error) => logged_status(
            "replacing profile keybar failed",
            &error,
            Code::Internal,
            "profile keybar could not be replaced",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn action_not_found(action_id: CmdPaletteActionId) -> Status {
    status(
        Code::NotFound,
        "command palette action was not found",
        ErrorDetail {
            command_palette_action_id: Some(*action_id.as_ref()),
            ..error_detail(ErrorReason::CommandPaletteActionNotFound)
        },
    )
}
