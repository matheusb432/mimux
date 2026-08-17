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
    set_profile_file_filter::{self, SetProfileFileFilterError},
    set_profile_project_appearance::{self, SetProfileProjectAppearanceError},
};
use mimux_models::{ProfileName, ProjectId};
use mimux_wire::{
    AddProfileProjectsApiError, AddProfileProjectsRequest, CreateProfileApiError,
    CreateProfileRequest, DeleteProfileApiError, DeleteProfileProjectApiError, GetProfilesApiError,
    MoveProfileProjectApiError, MoveProfileProjectRequest, ProfilesDto, SetActiveProfileApiError,
    SetActiveProfileRequest, SetProfileFileFilterApiError, SetProfileFileFilterRequest,
    SetProfileProjectAppearanceApiError, SetProfileProjectAppearanceRequest,
};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    http::{
        error::{ApiError, ApiResult, endpoint_error_responses},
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
const SET_PROFILE_FILE_FILTER_ROUTE: ApiRoute = ApiRoute::new(
    concatcp!(PROFILES_PATH, "/{profile_name}/file-filter"),
    "setProfileFileFilter",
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

endpoint_error_responses! {
    GetProfilesErrorResponses(GetProfilesApiError) {
        Unexpected => INTERNAL_SERVER_ERROR [Unexpected],
    }
}

endpoint_error_responses! {
    CreateProfileErrorResponses(CreateProfileApiError) {
        AlreadyExists => CONFLICT [AlreadyExists],
        Unexpected => INTERNAL_SERVER_ERROR [Unexpected],
    }
}

impl From<GetProfilesError> for ApiError<GetProfilesApiError> {
    fn from(error: GetProfilesError) -> Self {
        match error {
            GetProfilesError::Unexpected(inner) => {
                Self::logged_with_body("GetProfilesError", &inner, GetProfilesApiError::Unexpected)
            }
        }
    }
}

impl From<CreateProfileError> for ApiError<CreateProfileApiError> {
    fn from(error: CreateProfileError) -> Self {
        match error {
            CreateProfileError::AlreadyExists(profile_name) => {
                Self::with_body(CreateProfileApiError::AlreadyExists { profile_name })
            }
            CreateProfileError::Unexpected(inner) => Self::logged_with_body(
                "CreateProfileError",
                &inner,
                CreateProfileApiError::Unexpected,
            ),
        }
    }
}

endpoint_error_responses! {
    MoveProfileProjectErrorResponses(MoveProfileProjectApiError) {
        ProjectNotFound => NOT_FOUND [ProjectNotFound],
        Conflict => CONFLICT [Conflict],
        Unexpected => INTERNAL_SERVER_ERROR [Unexpected],
    }
}

endpoint_error_responses! {
    DeleteProfileErrorResponses(DeleteProfileApiError) {
        ProfileNotFound => NOT_FOUND [ProfileNotFound],
        Unexpected => INTERNAL_SERVER_ERROR [Unexpected],
    }
}

endpoint_error_responses! {
    SetProfileFileFilterErrorResponses(SetProfileFileFilterApiError) {
        ProfileNotFound => NOT_FOUND [ProfileNotFound],
        Unexpected => INTERNAL_SERVER_ERROR [Unexpected],
    }
}

endpoint_error_responses! {
    DeleteProfileProjectErrorResponses(DeleteProfileProjectApiError) {
        ProjectNotFound => NOT_FOUND [ProjectNotFound],
        Unexpected => INTERNAL_SERVER_ERROR [Unexpected],
    }
}

endpoint_error_responses! {
    SetProfileProjectAppearanceErrorResponses(SetProfileProjectAppearanceApiError) {
        ProjectNotFound => NOT_FOUND [ProjectNotFound],
        Unexpected => INTERNAL_SERVER_ERROR [Unexpected],
    }
}

endpoint_error_responses! {
    AddProfileProjectsErrorResponses(AddProfileProjectsApiError) {
        ProfileNotFound => NOT_FOUND [ProfileNotFound],
        Unexpected => INTERNAL_SERVER_ERROR [Unexpected],
    }
}

endpoint_error_responses! {
    SetActiveProfileErrorResponses(SetActiveProfileApiError) {
        ProfileNotFound => NOT_FOUND [ProfileNotFound],
        Unexpected => INTERNAL_SERVER_ERROR [Unexpected],
    }
}

impl From<MoveProfileProjectError> for ApiError<MoveProfileProjectApiError> {
    fn from(error: MoveProfileProjectError) -> Self {
        match error {
            MoveProfileProjectError::ProjectNotFound {
                profile_name,
                project_id,
            } => Self::with_body(MoveProfileProjectApiError::ProjectNotFound {
                profile_name,
                project_id,
            }),
            MoveProfileProjectError::Conflict => {
                Self::with_body(MoveProfileProjectApiError::Conflict)
            }
            MoveProfileProjectError::Unexpected(inner) => Self::logged_with_body(
                "MoveProfileProjectError",
                &inner,
                MoveProfileProjectApiError::Unexpected,
            ),
        }
    }
}

impl From<DeleteProfileError> for ApiError<DeleteProfileApiError> {
    fn from(error: DeleteProfileError) -> Self {
        match error {
            DeleteProfileError::ProfileNotFound(profile_name) => {
                Self::with_body(DeleteProfileApiError::ProfileNotFound { profile_name })
            }
            DeleteProfileError::Unexpected(inner) => Self::logged_with_body(
                "DeleteProfileError",
                &inner,
                DeleteProfileApiError::Unexpected,
            ),
        }
    }
}

impl From<SetProfileFileFilterError> for ApiError<SetProfileFileFilterApiError> {
    fn from(error: SetProfileFileFilterError) -> Self {
        match error {
            SetProfileFileFilterError::ProfileNotFound(profile_name) => {
                Self::with_body(SetProfileFileFilterApiError::ProfileNotFound { profile_name })
            }
            SetProfileFileFilterError::Unexpected(inner) => Self::logged_with_body(
                "SetProfileFileFilterError",
                &inner,
                SetProfileFileFilterApiError::Unexpected,
            ),
        }
    }
}

impl From<DeleteProfileProjectError> for ApiError<DeleteProfileProjectApiError> {
    fn from(error: DeleteProfileProjectError) -> Self {
        match error {
            DeleteProfileProjectError::ProjectNotFound {
                profile_name,
                project_id,
            } => Self::with_body(DeleteProfileProjectApiError::ProjectNotFound {
                profile_name,
                project_id,
            }),
            DeleteProfileProjectError::Unexpected(inner) => Self::logged_with_body(
                "DeleteProfileProjectError",
                &inner,
                DeleteProfileProjectApiError::Unexpected,
            ),
        }
    }
}

impl From<SetProfileProjectAppearanceError> for ApiError<SetProfileProjectAppearanceApiError> {
    fn from(error: SetProfileProjectAppearanceError) -> Self {
        match error {
            SetProfileProjectAppearanceError::ProjectNotFound {
                profile_name,
                project_id,
            } => Self::with_body(SetProfileProjectAppearanceApiError::ProjectNotFound {
                profile_name,
                project_id,
            }),
            SetProfileProjectAppearanceError::Unexpected(inner) => Self::logged_with_body(
                "SetProfileProjectAppearanceError",
                &inner,
                SetProfileProjectAppearanceApiError::Unexpected,
            ),
        }
    }
}

impl From<AddProfileProjectsError> for ApiError<AddProfileProjectsApiError> {
    fn from(error: AddProfileProjectsError) -> Self {
        match error {
            AddProfileProjectsError::ProfileNotFound(profile_name) => {
                Self::with_body(AddProfileProjectsApiError::ProfileNotFound { profile_name })
            }
            AddProfileProjectsError::Unexpected(inner) => Self::logged_with_body(
                "AddProfileProjectsError",
                &inner,
                AddProfileProjectsApiError::Unexpected,
            ),
        }
    }
}

impl From<SetActiveProfileError> for ApiError<SetActiveProfileApiError> {
    fn from(error: SetActiveProfileError) -> Self {
        match error {
            SetActiveProfileError::ProfileNotFound(profile_name) => {
                Self::with_body(SetActiveProfileApiError::ProfileNotFound { profile_name })
            }
            SetActiveProfileError::Unexpected(inner) => Self::logged_with_body(
                "SetActiveProfileError",
                &inner,
                SetActiveProfileApiError::Unexpected,
            ),
        }
    }
}

pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(routes!(get, create))
        .routes(routes!(move_project, delete_projects_profile))
        .routes(routes!(delete))
        .routes(routes!(set_file_filter))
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
        MoveProfileProjectErrorResponses,
    ),
    tag = MOVE_PROFILE_PROJECT_ROUTE.tag(),
)]
async fn move_project(
    State(state): State<AppState>,
    Json(request): Json<MoveProfileProjectRequest>,
) -> ApiResult<StatusCode, MoveProfileProjectApiError> {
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
        DeleteProfileErrorResponses,
    ),
    tag = DELETE_PROJECTS_PROFILE_ROUTE.tag(),
)]
async fn delete_projects_profile(
    State(state): State<AppState>,
) -> ApiResult<StatusCode, DeleteProfileApiError> {
    delete_reserved_profile(&state, "projects").await
}

#[utoipa::path(
    delete,
    path = DELETE_PROFILE_ROUTE.path(),
    operation_id = DELETE_PROFILE_ROUTE.operation_id(),
    params(("profile_name" = ProfileName, Path)),
    responses(
        (status = 204, description = "The profile was deleted."),
        DeleteProfileErrorResponses,
    ),
    tag = DELETE_PROFILE_ROUTE.tag(),
)]
async fn delete(
    State(state): State<AppState>,
    Path(profile_name): Path<ProfileName>,
) -> ApiResult<StatusCode, DeleteProfileApiError> {
    delete_named_profile(&state, profile_name).await
}

#[utoipa::path(
    patch,
    path = SET_PROFILE_FILE_FILTER_ROUTE.path(),
    operation_id = SET_PROFILE_FILE_FILTER_ROUTE.operation_id(),
    params(("profile_name" = ProfileName, Path)),
    request_body = SetProfileFileFilterRequest,
    responses(
        (status = 204, description = "The profile file filter was updated."),
        SetProfileFileFilterErrorResponses,
    ),
    tag = SET_PROFILE_FILE_FILTER_ROUTE.tag(),
)]
async fn set_file_filter(
    State(state): State<AppState>,
    Path(profile_name): Path<ProfileName>,
    Json(SetProfileFileFilterRequest { file_filter }): Json<SetProfileFileFilterRequest>,
) -> ApiResult<StatusCode, SetProfileFileFilterApiError> {
    set_profile_file_filter::execute(
        set_profile_file_filter::SetProfileFileFilter {
            profile_name,
            file_filter,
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
        DeleteProfileProjectErrorResponses,
    ),
    tag = DELETE_PROFILE_PROJECT_ROUTE.tag(),
)]
async fn delete_project(
    State(state): State<AppState>,
    Path((profile_name, project_id)): Path<(ProfileName, ProjectId)>,
) -> ApiResult<StatusCode, DeleteProfileProjectApiError> {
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
        SetProfileProjectAppearanceErrorResponses,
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
) -> ApiResult<StatusCode, SetProfileProjectAppearanceApiError> {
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
        AddProfileProjectsErrorResponses,
    ),
    tag = ADD_PROFILE_PROJECTS_ROUTE.tag(),
)]
async fn add_projects(
    State(state): State<AppState>,
    Path(profile_name): Path<ProfileName>,
    Json(AddProfileProjectsRequest { project_ids }): Json<AddProfileProjectsRequest>,
) -> ApiResult<StatusCode, AddProfileProjectsApiError> {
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
        SetActiveProfileErrorResponses,
    ),
    tag = SET_ACTIVE_PROFILE_ROUTE.tag(),
)]
async fn set_active(
    State(state): State<AppState>,
    Json(SetActiveProfileRequest { profile_name }): Json<SetActiveProfileRequest>,
) -> ApiResult<StatusCode, SetActiveProfileApiError> {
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
        DeleteProfileErrorResponses,
    ),
    tag = DELETE_ACTIVE_PROFILE_ROUTE.tag(),
)]
async fn delete_active_profile(
    State(state): State<AppState>,
) -> ApiResult<StatusCode, DeleteProfileApiError> {
    delete_reserved_profile(&state, "active").await
}

async fn delete_reserved_profile(
    state: &AppState,
    profile_name: &'static str,
) -> ApiResult<StatusCode, DeleteProfileApiError> {
    let profile_name = ProfileName::try_new(profile_name).map_err(|error| {
        ApiError::logged_with_body(
            "invalid reserved profile route name",
            &error,
            DeleteProfileApiError::Unexpected,
        )
    })?;
    delete_named_profile(state, profile_name).await
}

async fn delete_named_profile(
    state: &AppState,
    profile_name: ProfileName,
) -> ApiResult<StatusCode, DeleteProfileApiError> {
    delete_profile::execute(
        delete_profile::DeleteProfile { profile_name },
        &state.database,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use axum::{body::to_bytes, response::IntoResponse as _};
    use mimux_models::{ProfileName, ProjectId};

    use super::*;

    fn profile_name() -> ProfileName {
        ProfileName::try_new("work").unwrap()
    }

    fn project_id() -> ProjectId {
        ProjectId::try_new("MUX").unwrap()
    }

    async fn assert_json_response(
        response: axum::response::Response,
        status: StatusCode,
        expected_body: serde_json::Value,
    ) {
        assert_eq!(response.status(), status);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            expected_body
        );
    }

    #[tokio::test]
    async fn expected_profile_errors_preserve_authoritative_identifiers() {
        assert_json_response(
            ApiError::from(DeleteProfileError::ProfileNotFound(profile_name())).into_response(),
            StatusCode::NOT_FOUND,
            serde_json::json!({
                "code": "profile_not_found",
                "details": { "profile_name": "work" },
            }),
        )
        .await;
        assert_json_response(
            ApiError::from(SetProfileFileFilterError::ProfileNotFound(profile_name()))
                .into_response(),
            StatusCode::NOT_FOUND,
            serde_json::json!({
                "code": "profile_not_found",
                "details": { "profile_name": "work" },
            }),
        )
        .await;
        assert_json_response(
            ApiError::from(AddProfileProjectsError::ProfileNotFound(profile_name()))
                .into_response(),
            StatusCode::NOT_FOUND,
            serde_json::json!({
                "code": "profile_not_found",
                "details": { "profile_name": "work" },
            }),
        )
        .await;
        assert_json_response(
            ApiError::from(SetActiveProfileError::ProfileNotFound(profile_name())).into_response(),
            StatusCode::NOT_FOUND,
            serde_json::json!({
                "code": "profile_not_found",
                "details": { "profile_name": "work" },
            }),
        )
        .await;
    }

    #[tokio::test]
    async fn expected_profile_project_errors_preserve_authoritative_identifiers() {
        let expected = serde_json::json!({
            "code": "project_not_found",
            "details": { "profile_name": "work", "project_id": "MUX" },
        });
        assert_json_response(
            ApiError::from(MoveProfileProjectError::ProjectNotFound {
                profile_name: profile_name(),
                project_id: project_id(),
            })
            .into_response(),
            StatusCode::NOT_FOUND,
            expected.clone(),
        )
        .await;
        assert_json_response(
            ApiError::from(DeleteProfileProjectError::ProjectNotFound {
                profile_name: profile_name(),
                project_id: project_id(),
            })
            .into_response(),
            StatusCode::NOT_FOUND,
            expected.clone(),
        )
        .await;
        assert_json_response(
            ApiError::from(SetProfileProjectAppearanceError::ProjectNotFound {
                profile_name: profile_name(),
                project_id: project_id(),
            })
            .into_response(),
            StatusCode::NOT_FOUND,
            expected,
        )
        .await;
    }

    #[tokio::test]
    async fn ordering_conflicts_and_unexpected_failures_have_stable_codes() {
        assert_json_response(
            ApiError::from(MoveProfileProjectError::Conflict).into_response(),
            StatusCode::CONFLICT,
            serde_json::json!({ "code": "conflict" }),
        )
        .await;
        assert_json_response(
            ApiError::from(MoveProfileProjectError::Unexpected(anyhow::anyhow!(
                "database"
            )))
            .into_response(),
            StatusCode::INTERNAL_SERVER_ERROR,
            serde_json::json!({ "code": "unexpected" }),
        )
        .await;
    }
}
