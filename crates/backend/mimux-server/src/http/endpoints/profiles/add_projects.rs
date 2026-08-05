use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use mimux_application::profiles::add_profile_projects;

use crate::state::AppState;

pub async fn handle(
    State(state): State<AppState>,
    Path(profile_name): Path<String>,
    Json(request): Json<mimux_wire::AddProfileProjectsRequest>,
) -> Response {
    match add_profile_projects::execute(
        add_profile_projects::AddProfileProjects {
            profile_name,
            request,
        },
        &state.database,
    )
    .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => add_profile_projects_error(&error),
    }
}

fn add_profile_projects_error(error: &add_profile_projects::Error) -> Response {
    match error {
        add_profile_projects::Error::InvalidProject { .. } => {
            (StatusCode::BAD_REQUEST, error.to_string()).into_response()
        }
        add_profile_projects::Error::ProfileNotFound(_) => {
            (StatusCode::NOT_FOUND, error.to_string()).into_response()
        }
        add_profile_projects::Error::Unexpected(_) => {
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
