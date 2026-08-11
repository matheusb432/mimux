//! Profile HTTP endpoints.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use const_format::concatcp;
use mimux_application::profiles::{
    add_profile_projects::{self, AddProfileProjectsError},
    create_profile::{self, CreateProfileError},
    delete_profile::{self, DeleteProfileError},
    delete_profile_project::{self, DeleteProfileProjectError},
    get_profiles::{self, GetProfilesError},
    move_profile_project::{self, MoveProfileProjectError},
    set_active_profile::{self, SetActiveProfileError},
    set_profile_file_access::{self, SetProfileFileAccessError},
    set_profile_project_appearance::{self, SetProfileProjectAppearanceError},
};
use mimux_models::{ProfileName, ProjectId};
use mimux_wire::{
    AddProfileProjectsRequest, CreateProfileApiError, CreateProfileRequest, GetProfilesApiError,
    MoveProfileProjectRequest, ProfilesDto, SetActiveProfileRequest, SetProfileFileAccessRequest,
    SetProfileProjectAppearanceRequest,
};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    http::{
        error::{ApiError, ApiResult, endpoint_errors},
        route::ApiRoute,
    },
    state::AppState,
};

const PROFILES_PATH: &str = "/profiles";
const PROFILES_TAG: &str = "profiles";

const GET_PROFILES_ROUTE: ApiRoute = ApiRoute::new(PROFILES_PATH, "getProfiles", PROFILES_TAG);
const CREATE_PROFILE_ROUTE: ApiRoute = ApiRoute::new(PROFILES_PATH, "createProfile", PROFILES_TAG);
const MOVE_PROFILE_PROJECT_ROUTE: ApiRoute = ApiRoute::new(
    concatcp!(PROFILES_PATH, "/projects"),
    "moveProfileProject",
    PROFILES_TAG,
);
const DELETE_PROJECTS_PROFILE_ROUTE: ApiRoute = ApiRoute::new(
    concatcp!(PROFILES_PATH, "/projects"),
    "deleteProjectsProfile",
    PROFILES_TAG,
);
const DELETE_PROFILE_ROUTE: ApiRoute = ApiRoute::new(
    concatcp!(PROFILES_PATH, "/{profile_name}"),
    "deleteProfile",
    PROFILES_TAG,
);
const SET_PROFILE_FILE_ACCESS_ROUTE: ApiRoute = ApiRoute::new(
    concatcp!(PROFILES_PATH, "/{profile_name}/file-access"),
    "setProfileFileAccess",
    PROFILES_TAG,
);
const DELETE_PROFILE_PROJECT_ROUTE: ApiRoute = ApiRoute::new(
    concatcp!(PROFILES_PATH, "/{profile_name}/projects/{project_id}"),
    "deleteProfileProject",
    PROFILES_TAG,
);
const SET_PROFILE_PROJECT_APPEARANCE_ROUTE: ApiRoute = ApiRoute::new(
    concatcp!(
        PROFILES_PATH,
        "/{profile_name}/projects/{project_id}/appearance"
    ),
    "setProfileProjectAppearance",
    PROFILES_TAG,
);
const ADD_PROFILE_PROJECTS_ROUTE: ApiRoute = ApiRoute::new(
    concatcp!(PROFILES_PATH, "/{profile_name}/projects"),
    "addProfileProjects",
    PROFILES_TAG,
);
const SET_ACTIVE_PROFILE_ROUTE: ApiRoute = ApiRoute::new(
    concatcp!(PROFILES_PATH, "/active"),
    "setActiveProfile",
    PROFILES_TAG,
);
const DELETE_ACTIVE_PROFILE_ROUTE: ApiRoute = ApiRoute::new(
    concatcp!(PROFILES_PATH, "/active"),
    "deleteActiveProfile",
    PROFILES_TAG,
);

#[allow(dead_code)]
#[derive(utoipa::IntoResponses)]
enum GetProfilesErrorResponses {
    #[response(
        status = INTERNAL_SERVER_ERROR,
        description = "The profiles could not be loaded."
    )]
    Unexpected(GetProfilesApiError),
}

#[allow(dead_code)]
#[derive(utoipa::IntoResponses)]
enum CreateProfileErrorResponses {
    #[response(status = CONFLICT, description = "The profile name is already in use.")]
    AlreadyExists(CreateProfileApiError),
    #[response(
        status = INTERNAL_SERVER_ERROR,
        description = "The profile could not be created."
    )]
    Unexpected(CreateProfileApiError),
}

impl From<GetProfilesError> for ApiError<GetProfilesApiError> {
    fn from(error: GetProfilesError) -> Self {
        match error {
            GetProfilesError::Unexpected(inner) => Self::internal_with_body(
                "GetProfilesError",
                &inner,
                GetProfilesApiError::Unexpected,
            ),
        }
    }
}

impl From<CreateProfileError> for ApiError<CreateProfileApiError> {
    fn from(error: CreateProfileError) -> Self {
        match error {
            CreateProfileError::AlreadyExists(profile_name) => Self::with_body(
                StatusCode::CONFLICT,
                CreateProfileApiError::AlreadyExists { profile_name },
            ),
            CreateProfileError::Unexpected(inner) => Self::internal_with_body(
                "CreateProfileError",
                &inner,
                CreateProfileApiError::Unexpected,
            ),
        }
    }
}

endpoint_errors! {
    MoveProfileProjectError => MoveProfileProjectApiError,
    {
        ProjectNotFound => NOT_FOUND: "The profile project does not exist.",
        Conflict => CONFLICT: "The persisted ordering no longer matches the request.",
    }
}

endpoint_errors! {
    DeleteProfileError => DeleteProfileApiError,
    {
        ProfileNotFound => NOT_FOUND: "The profile does not exist.",
    }
}

endpoint_errors! {
    SetProfileFileAccessError => SetProfileFileAccessApiError,
    {
        ProfileNotFound => NOT_FOUND: "The profile does not exist.",
    }
}

endpoint_errors! {
    DeleteProfileProjectError => DeleteProfileProjectApiError,
    {
        ProjectNotFound => NOT_FOUND: "The profile project does not exist.",
    }
}

endpoint_errors! {
    SetProfileProjectAppearanceError => SetProfileProjectAppearanceApiError,
    {
        ProjectNotFound => NOT_FOUND: "The profile project does not exist.",
    }
}

endpoint_errors! {
    AddProfileProjectsError => AddProfileProjectsApiError,
    {
        ProfileNotFound => NOT_FOUND: "The profile does not exist.",
    }
}

endpoint_errors! {
    SetActiveProfileError => SetActiveProfileApiError,
    {
        ProfileNotFound => NOT_FOUND: "The profile does not exist.",
    }
}

pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(routes!(get, create))
        .routes(routes!(move_project, delete_projects_profile))
        .routes(routes!(delete))
        .routes(routes!(set_file_access))
        .routes(routes!(delete_project))
        .routes(routes!(set_project_appearance))
        .routes(routes!(add_projects))
        .routes(routes!(set_active, delete_active_profile))
}

#[utoipa::path(
    get,
    path = GET_PROFILES_ROUTE.path(),
    operation_id = GET_PROFILES_ROUTE.operation_id(),
    responses(
        (status = 200, description = "The ordered profiles and active profile name.", body = ProfilesDto),
        GetProfilesErrorResponses,
    ),
    tag = GET_PROFILES_ROUTE.tag(),
)]
async fn get(State(state): State<AppState>) -> ApiResult<Json<ProfilesDto>, GetProfilesApiError> {
    let profiles =
        get_profiles::execute(get_profiles::GetProfiles, &state.database, &state.projects).await?;
    Ok(Json(ProfilesDto::from(&profiles)))
}

#[utoipa::path(
    post,
    path = CREATE_PROFILE_ROUTE.path(),
    operation_id = CREATE_PROFILE_ROUTE.operation_id(),
    request_body = CreateProfileRequest,
    responses(
        (status = 204, description = "The profile was created."),
        CreateProfileErrorResponses,
    ),
    tag = CREATE_PROFILE_ROUTE.tag(),
)]
async fn create(
    State(state): State<AppState>,
    Json(CreateProfileRequest { profile_name }): Json<CreateProfileRequest>,
) -> ApiResult<StatusCode, CreateProfileApiError> {
    create_profile::execute(
        create_profile::CreateProfile { profile_name },
        &state.database,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    patch,
    path = MOVE_PROFILE_PROJECT_ROUTE.path(),
    operation_id = MOVE_PROFILE_PROJECT_ROUTE.operation_id(),
    request_body = MoveProfileProjectRequest,
    responses(
        (status = 204, description = "The profile project ordering was updated."),
        MoveProfileProjectApiError,
    ),
    tag = MOVE_PROFILE_PROJECT_ROUTE.tag(),
)]
async fn move_project(
    State(state): State<AppState>,
    Json(request): Json<MoveProfileProjectRequest>,
) -> ApiResult<StatusCode> {
    let MoveProfileProjectRequest {
        profile_name,
        project_id,
        position,
        direction,
        adjacent_project_id,
    } = request;
    move_profile_project::execute(
        move_profile_project::MoveProfileProject {
            profile_name,
            project_id,
            position,
            direction,
            adjacent_project_id,
        },
        &state.database,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    delete,
    path = DELETE_PROJECTS_PROFILE_ROUTE.path(),
    operation_id = DELETE_PROJECTS_PROFILE_ROUTE.operation_id(),
    responses(
        (status = 204, description = "The profile named projects was deleted."),
        DeleteProfileApiError,
    ),
    tag = DELETE_PROJECTS_PROFILE_ROUTE.tag(),
)]
async fn delete_projects_profile(State(state): State<AppState>) -> ApiResult<StatusCode> {
    delete_reserved_profile(&state, "projects").await
}

#[utoipa::path(
    delete,
    path = DELETE_PROFILE_ROUTE.path(),
    operation_id = DELETE_PROFILE_ROUTE.operation_id(),
    params(("profile_name" = ProfileName, Path)),
    responses(
        (status = 204, description = "The profile was deleted."),
        DeleteProfileApiError,
    ),
    tag = DELETE_PROFILE_ROUTE.tag(),
)]
async fn delete(
    State(state): State<AppState>,
    Path(profile_name): Path<ProfileName>,
) -> ApiResult<StatusCode> {
    delete_named_profile(&state, profile_name).await
}

#[utoipa::path(
    patch,
    path = SET_PROFILE_FILE_ACCESS_ROUTE.path(),
    operation_id = SET_PROFILE_FILE_ACCESS_ROUTE.operation_id(),
    params(("profile_name" = ProfileName, Path)),
    request_body = SetProfileFileAccessRequest,
    responses(
        (status = 204, description = "The profile file-access setting was updated."),
        SetProfileFileAccessApiError,
    ),
    tag = SET_PROFILE_FILE_ACCESS_ROUTE.tag(),
)]
async fn set_file_access(
    State(state): State<AppState>,
    Path(profile_name): Path<ProfileName>,
    Json(SetProfileFileAccessRequest { all_files_enabled }): Json<SetProfileFileAccessRequest>,
) -> ApiResult<StatusCode> {
    set_profile_file_access::execute(
        set_profile_file_access::SetProfileFileAccess {
            profile_name,
            all_files_enabled,
        },
        &state.database,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    delete,
    path = DELETE_PROFILE_PROJECT_ROUTE.path(),
    operation_id = DELETE_PROFILE_PROJECT_ROUTE.operation_id(),
    params(
        ("profile_name" = ProfileName, Path),
        ("project_id" = ProjectId, Path),
    ),
    responses(
        (status = 204, description = "The project was removed from the profile."),
        DeleteProfileProjectApiError,
    ),
    tag = DELETE_PROFILE_PROJECT_ROUTE.tag(),
)]
async fn delete_project(
    State(state): State<AppState>,
    Path((profile_name, project_id)): Path<(ProfileName, ProjectId)>,
) -> ApiResult<StatusCode> {
    delete_profile_project::execute(
        delete_profile_project::DeleteProfileProject {
            profile_name,
            project_id,
        },
        &state.database,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    patch,
    path = SET_PROFILE_PROJECT_APPEARANCE_ROUTE.path(),
    operation_id = SET_PROFILE_PROJECT_APPEARANCE_ROUTE.operation_id(),
    params(
        ("profile_name" = ProfileName, Path),
        ("project_id" = ProjectId, Path),
    ),
    request_body = SetProfileProjectAppearanceRequest,
    responses(
        (status = 204, description = "The profile project appearance was updated."),
        SetProfileProjectAppearanceApiError,
    ),
    tag = SET_PROFILE_PROJECT_APPEARANCE_ROUTE.tag(),
)]
async fn set_project_appearance(
    State(state): State<AppState>,
    Path((profile_name, project_id)): Path<(ProfileName, ProjectId)>,
    Json(SetProfileProjectAppearanceRequest {
        icon,
        color_override,
    }): Json<SetProfileProjectAppearanceRequest>,
) -> ApiResult<StatusCode> {
    set_profile_project_appearance::execute(
        set_profile_project_appearance::SetProfileProjectAppearance {
            profile_name,
            project_id,
            icon,
            color_override,
        },
        &state.database,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = ADD_PROFILE_PROJECTS_ROUTE.path(),
    operation_id = ADD_PROFILE_PROJECTS_ROUTE.operation_id(),
    params(("profile_name" = ProfileName, Path)),
    request_body = AddProfileProjectsRequest,
    responses(
        (status = 204, description = "The projects were added to the profile."),
        AddProfileProjectsApiError,
    ),
    tag = ADD_PROFILE_PROJECTS_ROUTE.tag(),
)]
async fn add_projects(
    State(state): State<AppState>,
    Path(profile_name): Path<ProfileName>,
    Json(AddProfileProjectsRequest { project_ids }): Json<AddProfileProjectsRequest>,
) -> ApiResult<StatusCode> {
    add_profile_projects::execute(
        add_profile_projects::AddProfileProjects {
            profile_name,
            project_ids,
        },
        &state.database,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = SET_ACTIVE_PROFILE_ROUTE.path(),
    operation_id = SET_ACTIVE_PROFILE_ROUTE.operation_id(),
    request_body = SetActiveProfileRequest,
    responses(
        (status = 204, description = "The profile is active."),
        SetActiveProfileApiError,
    ),
    tag = SET_ACTIVE_PROFILE_ROUTE.tag(),
)]
async fn set_active(
    State(state): State<AppState>,
    Json(SetActiveProfileRequest { profile_name }): Json<SetActiveProfileRequest>,
) -> ApiResult<StatusCode> {
    set_active_profile::execute(
        set_active_profile::SetActiveProfile { profile_name },
        &state.database,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    delete,
    path = DELETE_ACTIVE_PROFILE_ROUTE.path(),
    operation_id = DELETE_ACTIVE_PROFILE_ROUTE.operation_id(),
    responses(
        (status = 204, description = "The profile named active was deleted."),
        DeleteProfileApiError,
    ),
    tag = DELETE_ACTIVE_PROFILE_ROUTE.tag(),
)]
async fn delete_active_profile(State(state): State<AppState>) -> ApiResult<StatusCode> {
    delete_reserved_profile(&state, "active").await
}

async fn delete_reserved_profile(
    state: &AppState,
    profile_name: &'static str,
) -> ApiResult<StatusCode> {
    let profile_name = ProfileName::try_new(profile_name)
        .map_err(|error| ApiError::internal("invalid reserved profile route name", &error))?;
    delete_named_profile(state, profile_name).await
}

async fn delete_named_profile(
    state: &AppState,
    profile_name: ProfileName,
) -> ApiResult<StatusCode> {
    delete_profile::execute(
        delete_profile::DeleteProfile { profile_name },
        &state.database,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
