use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use mimux_application::profiles::move_profile_project;
use mimux_wire::MoveProfileProjectRequest;

use crate::state::AppState;

pub async fn handle(
    State(state): State<AppState>,
    Json(request): Json<MoveProfileProjectRequest>,
) -> Response {
    match move_profile_project::execute(
        move_profile_project::MoveProfileProject { request },
        &state.database,
    )
    .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => move_project_error(&error),
    }
}

fn move_project_error(error: &move_profile_project::Error) -> Response {
    match error {
        move_profile_project::Error::ProjectNotFound { .. } => {
            (StatusCode::NOT_FOUND, error.to_string()).into_response()
        }
        move_profile_project::Error::Conflict => {
            (StatusCode::CONFLICT, error.to_string()).into_response()
        }
        move_profile_project::Error::Unexpected(_) => {
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
