use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use mimux_application::profiles::delete_profile;

use crate::state::AppState;

pub async fn handle(State(state): State<AppState>, Path(profile_name): Path<String>) -> Response {
    delete_profile(&state, profile_name).await
}

pub async fn handle_active(State(state): State<AppState>) -> Response {
    delete_profile(&state, "active".to_owned()).await
}

pub async fn handle_projects(State(state): State<AppState>) -> Response {
    delete_profile(&state, "projects".to_owned()).await
}

async fn delete_profile(state: &AppState, profile_name: String) -> Response {
    match delete_profile::execute(
        delete_profile::DeleteProfile { profile_name },
        &state.database,
    )
    .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => delete_error(&error),
    }
}

fn delete_error(error: &delete_profile::Error) -> Response {
    match error {
        delete_profile::Error::ProfileNotFound { .. } => {
            (StatusCode::NOT_FOUND, error.to_string()).into_response()
        }
        delete_profile::Error::Unexpected(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
