//! Command-palette action and profile-menu HTTP endpoints.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use const_format::concatcp;
use mimux_application::cmd_palette_actions::{
    create_cmd_palette_action::{self, CreateCmdPaletteActionError},
    delete_cmd_palette_action::{self, DeleteCmdPaletteActionError},
    get_cmd_palette_actions::{self, GetCmdPaletteActionsError},
    get_profile_cmd_palette::{self, GetProfileCmdPaletteError},
    replace_profile_cmd_palette::{self, ReplaceProfileCmdPaletteError},
    update_cmd_palette_action::{self, UpdateCmdPaletteActionError},
};
use mimux_models::{CmdPaletteActionId, ProfileName};
use mimux_wire::{
    CmdPaletteActionDto, CmdPaletteActionRequest, CmdPaletteActionsDto,
    CreateCmdPaletteActionApiError, DeleteCmdPaletteActionApiError, GetCmdPaletteActionsApiError,
    GetProfileCmdPaletteApiError, ProfileCmdPaletteDto, ReplaceProfileCmdPaletteApiError,
    ReplaceProfileCmdPaletteRequest, UpdateCmdPaletteActionApiError,
};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    http::{
        error::{ApiError, ApiResult, endpoint_error_responses},
        route::ApiRoute,
    },
    state::AppState,
};

const CMD_PALETTE_ACTIONS_PATH: &str = "/cmd-palette-actions";
const CMD_PALETTE_ACTIONS_TAG: &str = "cmd-palette-actions";

const GET_CMD_PALETTE_ACTIONS_ROUTE: ApiRoute = ApiRoute::new(
    CMD_PALETTE_ACTIONS_PATH,
    "getCmdPaletteActions",
    CMD_PALETTE_ACTIONS_TAG,
);
const CREATE_CMD_PALETTE_ACTION_ROUTE: ApiRoute = ApiRoute::new(
    CMD_PALETTE_ACTIONS_PATH,
    "createCmdPaletteAction",
    CMD_PALETTE_ACTIONS_TAG,
);
const UPDATE_CMD_PALETTE_ACTION_ROUTE: ApiRoute = ApiRoute::new(
    concatcp!(CMD_PALETTE_ACTIONS_PATH, "/{cmd_palette_action_id}"),
    "updateCmdPaletteAction",
    CMD_PALETTE_ACTIONS_TAG,
);
const DELETE_CMD_PALETTE_ACTION_ROUTE: ApiRoute = ApiRoute::new(
    concatcp!(CMD_PALETTE_ACTIONS_PATH, "/{cmd_palette_action_id}"),
    "deleteCmdPaletteAction",
    CMD_PALETTE_ACTIONS_TAG,
);
const GET_PROFILE_CMD_PALETTE_ROUTE: ApiRoute = ApiRoute::new(
    "/profiles/{profile_name}/cmd-palette",
    "getProfileCmdPalette",
    CMD_PALETTE_ACTIONS_TAG,
);
const REPLACE_PROFILE_CMD_PALETTE_ROUTE: ApiRoute = ApiRoute::new(
    "/profiles/{profile_name}/cmd-palette",
    "replaceProfileCmdPalette",
    CMD_PALETTE_ACTIONS_TAG,
);

endpoint_error_responses! {
    GetCmdPaletteActionsErrorResponses(GetCmdPaletteActionsApiError) {
        Unexpected => INTERNAL_SERVER_ERROR [Unexpected],
    }
}

endpoint_error_responses! {
    CreateCmdPaletteActionErrorResponses(CreateCmdPaletteActionApiError) {
        InvalidDefinition => BAD_REQUEST [InvalidDefinition],
        Conflict => CONFLICT [AlreadyExists, LimitReached],
        Unexpected => INTERNAL_SERVER_ERROR [Unexpected],
    }
}

endpoint_error_responses! {
    UpdateCmdPaletteActionErrorResponses(UpdateCmdPaletteActionApiError) {
        InvalidDefinition => BAD_REQUEST [InvalidDefinition],
        NotFound => NOT_FOUND [NotFound],
        AlreadyExists => CONFLICT [AlreadyExists],
        Unexpected => INTERNAL_SERVER_ERROR [Unexpected],
    }
}

endpoint_error_responses! {
    DeleteCmdPaletteActionErrorResponses(DeleteCmdPaletteActionApiError) {
        NotFound => NOT_FOUND [NotFound],
        InUse => CONFLICT [InUse],
        Unexpected => INTERNAL_SERVER_ERROR [Unexpected],
    }
}

endpoint_error_responses! {
    GetProfileCmdPaletteErrorResponses(GetProfileCmdPaletteApiError) {
        ProfileNotFound => NOT_FOUND [ProfileNotFound],
        Unexpected => INTERNAL_SERVER_ERROR [Unexpected],
    }
}

endpoint_error_responses! {
    ReplaceProfileCmdPaletteErrorResponses(ReplaceProfileCmdPaletteApiError) {
        InvalidConfiguration => BAD_REQUEST [InvalidConfiguration],
        NotFound => NOT_FOUND [ProfileNotFound, CmdPaletteActionNotFound],
        Unexpected => INTERNAL_SERVER_ERROR [Unexpected],
    }
}

impl From<GetCmdPaletteActionsError> for ApiError<GetCmdPaletteActionsApiError> {
    fn from(error: GetCmdPaletteActionsError) -> Self {
        match error {
            GetCmdPaletteActionsError::Unexpected(inner) => Self::logged_with_body(
                "GetCmdPaletteActionsError",
                &inner,
                GetCmdPaletteActionsApiError::Unexpected,
            ),
        }
    }
}

impl From<CreateCmdPaletteActionError> for ApiError<CreateCmdPaletteActionApiError> {
    fn from(error: CreateCmdPaletteActionError) -> Self {
        match error {
            CreateCmdPaletteActionError::AlreadyExists(label) => {
                Self::with_body(CreateCmdPaletteActionApiError::AlreadyExists { label })
            }
            CreateCmdPaletteActionError::LimitReached => {
                Self::with_body(CreateCmdPaletteActionApiError::LimitReached)
            }
            CreateCmdPaletteActionError::Unexpected(inner) => Self::logged_with_body(
                "CreateCmdPaletteActionError",
                &inner,
                CreateCmdPaletteActionApiError::Unexpected,
            ),
        }
    }
}

impl From<UpdateCmdPaletteActionError> for ApiError<UpdateCmdPaletteActionApiError> {
    fn from(error: UpdateCmdPaletteActionError) -> Self {
        match error {
            UpdateCmdPaletteActionError::NotFound(cmd_palette_action_id) => {
                Self::with_body(UpdateCmdPaletteActionApiError::NotFound {
                    cmd_palette_action_id,
                })
            }
            UpdateCmdPaletteActionError::AlreadyExists(label) => {
                Self::with_body(UpdateCmdPaletteActionApiError::AlreadyExists { label })
            }
            UpdateCmdPaletteActionError::Unexpected(inner) => Self::logged_with_body(
                "UpdateCmdPaletteActionError",
                &inner,
                UpdateCmdPaletteActionApiError::Unexpected,
            ),
        }
    }
}

impl From<DeleteCmdPaletteActionError> for ApiError<DeleteCmdPaletteActionApiError> {
    fn from(error: DeleteCmdPaletteActionError) -> Self {
        match error {
            DeleteCmdPaletteActionError::NotFound(cmd_palette_action_id) => {
                Self::with_body(DeleteCmdPaletteActionApiError::NotFound {
                    cmd_palette_action_id,
                })
            }
            DeleteCmdPaletteActionError::InUse(cmd_palette_action_id) => {
                Self::with_body(DeleteCmdPaletteActionApiError::InUse {
                    cmd_palette_action_id,
                })
            }
            DeleteCmdPaletteActionError::Unexpected(inner) => Self::logged_with_body(
                "DeleteCmdPaletteActionError",
                &inner,
                DeleteCmdPaletteActionApiError::Unexpected,
            ),
        }
    }
}

impl From<GetProfileCmdPaletteError> for ApiError<GetProfileCmdPaletteApiError> {
    fn from(error: GetProfileCmdPaletteError) -> Self {
        match error {
            GetProfileCmdPaletteError::ProfileNotFound(profile_name) => {
                Self::with_body(GetProfileCmdPaletteApiError::ProfileNotFound { profile_name })
            }
            GetProfileCmdPaletteError::Unexpected(inner) => Self::logged_with_body(
                "GetProfileCmdPaletteError",
                &inner,
                GetProfileCmdPaletteApiError::Unexpected,
            ),
        }
    }
}

impl From<ReplaceProfileCmdPaletteError> for ApiError<ReplaceProfileCmdPaletteApiError> {
    fn from(error: ReplaceProfileCmdPaletteError) -> Self {
        match error {
            ReplaceProfileCmdPaletteError::ProfileNotFound(profile_name) => {
                Self::with_body(ReplaceProfileCmdPaletteApiError::ProfileNotFound { profile_name })
            }
            ReplaceProfileCmdPaletteError::CmdPaletteActionNotFound(cmd_palette_action_id) => {
                Self::with_body(ReplaceProfileCmdPaletteApiError::CmdPaletteActionNotFound {
                    cmd_palette_action_id,
                })
            }
            ReplaceProfileCmdPaletteError::Unexpected(inner) => Self::logged_with_body(
                "ReplaceProfileCmdPaletteError",
                &inner,
                ReplaceProfileCmdPaletteApiError::Unexpected,
            ),
        }
    }
}

pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(routes!(get_actions, create_action))
        .routes(routes!(update_action, delete_action))
        .routes(routes!(
            get_profile_cmd_palette,
            replace_profile_cmd_palette
        ))
}

#[utoipa::path(
    get,
    path = GET_CMD_PALETTE_ACTIONS_ROUTE.path(),
    operation_id = GET_CMD_PALETTE_ACTIONS_ROUTE.operation_id(),
    responses(
        (status = 200, description = "The reusable user-defined command palette actions.", body = CmdPaletteActionsDto),
        GetCmdPaletteActionsErrorResponses,
    ),
    tag = GET_CMD_PALETTE_ACTIONS_ROUTE.tag(),
)]
async fn get_actions(
    State(state): State<AppState>,
) -> ApiResult<Json<CmdPaletteActionsDto>, GetCmdPaletteActionsApiError> {
    let actions = get_cmd_palette_actions::execute(
        get_cmd_palette_actions::GetCmdPaletteActions,
        &state.database,
    )
    .await?;
    Ok(Json(CmdPaletteActionsDto {
        actions: actions.iter().map(CmdPaletteActionDto::from).collect(),
    }))
}

#[utoipa::path(
    post,
    path = CREATE_CMD_PALETTE_ACTION_ROUTE.path(),
    operation_id = CREATE_CMD_PALETTE_ACTION_ROUTE.operation_id(),
    request_body = CmdPaletteActionRequest,
    responses(
        (status = 201, description = "The reusable command palette action was created.", body = CmdPaletteActionDto),
        CreateCmdPaletteActionErrorResponses,
    ),
    tag = CREATE_CMD_PALETTE_ACTION_ROUTE.tag(),
)]
async fn create_action(
    State(state): State<AppState>,
    Json(request): Json<CmdPaletteActionRequest>,
) -> ApiResult<(StatusCode, Json<CmdPaletteActionDto>), CreateCmdPaletteActionApiError> {
    let configuration = request
        .try_into()
        .map_err(|_| ApiError::with_body(CreateCmdPaletteActionApiError::InvalidDefinition))?;
    let action = create_cmd_palette_action::execute(
        create_cmd_palette_action::CreateCmdPaletteAction { configuration },
        &state.database,
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(CmdPaletteActionDto::from(&action)),
    ))
}

#[utoipa::path(
    put,
    path = UPDATE_CMD_PALETTE_ACTION_ROUTE.path(),
    operation_id = UPDATE_CMD_PALETTE_ACTION_ROUTE.operation_id(),
    params(("cmd_palette_action_id" = CmdPaletteActionId, Path)),
    request_body = CmdPaletteActionRequest,
    responses(
        (status = 200, description = "The reusable command palette action was replaced.", body = CmdPaletteActionDto),
        UpdateCmdPaletteActionErrorResponses,
    ),
    tag = UPDATE_CMD_PALETTE_ACTION_ROUTE.tag(),
)]
async fn update_action(
    State(state): State<AppState>,
    Path(cmd_palette_action_id): Path<CmdPaletteActionId>,
    Json(request): Json<CmdPaletteActionRequest>,
) -> ApiResult<Json<CmdPaletteActionDto>, UpdateCmdPaletteActionApiError> {
    let configuration = request
        .try_into()
        .map_err(|_| ApiError::with_body(UpdateCmdPaletteActionApiError::InvalidDefinition))?;
    let action = update_cmd_palette_action::execute(
        update_cmd_palette_action::UpdateCmdPaletteAction {
            cmd_palette_action_id,
            configuration,
        },
        &state.database,
    )
    .await?;
    Ok(Json(CmdPaletteActionDto::from(&action)))
}

#[utoipa::path(
    delete,
    path = DELETE_CMD_PALETTE_ACTION_ROUTE.path(),
    operation_id = DELETE_CMD_PALETTE_ACTION_ROUTE.operation_id(),
    params(("cmd_palette_action_id" = CmdPaletteActionId, Path)),
    responses(
        (status = 204, description = "The reusable command palette action was deleted."),
        DeleteCmdPaletteActionErrorResponses,
    ),
    tag = DELETE_CMD_PALETTE_ACTION_ROUTE.tag(),
)]
async fn delete_action(
    State(state): State<AppState>,
    Path(cmd_palette_action_id): Path<CmdPaletteActionId>,
) -> ApiResult<StatusCode, DeleteCmdPaletteActionApiError> {
    delete_cmd_palette_action::execute(
        delete_cmd_palette_action::DeleteCmdPaletteAction {
            cmd_palette_action_id,
        },
        &state.database,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    get,
    path = GET_PROFILE_CMD_PALETTE_ROUTE.path(),
    operation_id = GET_PROFILE_CMD_PALETTE_ROUTE.operation_id(),
    params(("profile_name" = ProfileName, Path)),
    responses(
        (status = 200, description = "The profile-owned command palette menu graph.", body = ProfileCmdPaletteDto),
        GetProfileCmdPaletteErrorResponses,
    ),
    tag = GET_PROFILE_CMD_PALETTE_ROUTE.tag(),
)]
async fn get_profile_cmd_palette(
    State(state): State<AppState>,
    Path(profile_name): Path<ProfileName>,
) -> ApiResult<Json<ProfileCmdPaletteDto>, GetProfileCmdPaletteApiError> {
    let cmd_palette = get_profile_cmd_palette::execute(
        get_profile_cmd_palette::GetProfileCmdPalette { profile_name },
        &state.database,
    )
    .await?;
    Ok(Json(ProfileCmdPaletteDto::from(&cmd_palette)))
}

#[utoipa::path(
    put,
    path = REPLACE_PROFILE_CMD_PALETTE_ROUTE.path(),
    operation_id = REPLACE_PROFILE_CMD_PALETTE_ROUTE.operation_id(),
    params(("profile_name" = ProfileName, Path)),
    request_body = ReplaceProfileCmdPaletteRequest,
    responses(
        (status = 200, description = "The profile-owned command palette menu graph was replaced.", body = ProfileCmdPaletteDto),
        ReplaceProfileCmdPaletteErrorResponses,
    ),
    tag = REPLACE_PROFILE_CMD_PALETTE_ROUTE.tag(),
)]
async fn replace_profile_cmd_palette(
    State(state): State<AppState>,
    Path(profile_name): Path<ProfileName>,
    Json(request): Json<ReplaceProfileCmdPaletteRequest>,
) -> ApiResult<Json<ProfileCmdPaletteDto>, ReplaceProfileCmdPaletteApiError> {
    let graph = request
        .try_into_graph()
        .map_err(|_| ApiError::with_body(ReplaceProfileCmdPaletteApiError::InvalidConfiguration))?;
    let cmd_palette = replace_profile_cmd_palette::execute(
        replace_profile_cmd_palette::ReplaceProfileCmdPalette {
            profile_name,
            graph,
        },
        &state.database,
    )
    .await?;
    Ok(Json(ProfileCmdPaletteDto::from(&cmd_palette)))
}
