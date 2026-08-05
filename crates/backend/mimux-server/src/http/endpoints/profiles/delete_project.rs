use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use mimux_application::profiles::delete_profile_project;

use crate::state::AppState;

pub async fn handle(
    State(state): State<AppState>,
    Path((profile_name, project_session_name)): Path<(String, String)>,
) -> Response {
    match delete_profile_project::execute(
        delete_profile_project::DeleteProfileProject {
            profile_name,
            project_session_name,
        },
        &state.database,
    )
    .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => delete_project_error(&error),
    }
}

fn delete_project_error(error: &delete_profile_project::Error) -> Response {
    match error {
        delete_profile_project::Error::ProjectNotFound { .. } => {
            (StatusCode::NOT_FOUND, error.to_string()).into_response()
        }
        delete_profile_project::Error::Unexpected(_) => {
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
