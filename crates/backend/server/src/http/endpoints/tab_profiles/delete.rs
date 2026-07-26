use application::tab_profiles::delete_tab_profile;
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};

use crate::state::AppState;

pub async fn handle(State(state): State<AppState>, Path(profile): Path<String>) -> Response {
    delete_profile(&state, profile).await
}

pub async fn handle_active(State(state): State<AppState>) -> Response {
    delete_profile(&state, "active".to_owned()).await
}

pub async fn handle_tabs(State(state): State<AppState>) -> Response {
    delete_profile(&state, "tabs".to_owned()).await
}

async fn delete_profile(state: &AppState, profile: String) -> Response {
    match delete_tab_profile::execute(
        delete_tab_profile::DeleteTabProfile { profile },
        &state.database,
    )
    .await
    {
        Ok(profiles) => Json(wire::TabProfilesDto::from(&profiles)).into_response(),
        Err(error) => delete_error(&error),
    }
}

fn delete_error(error: &delete_tab_profile::Error) -> Response {
    match error {
        delete_tab_profile::Error::ProfileNotFound { .. } => {
            (StatusCode::NOT_FOUND, error.to_string()).into_response()
        }
        delete_tab_profile::Error::Unexpected(_) => {
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
