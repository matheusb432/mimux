use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use mimux_application::profiles::set_active_profile;
use mimux_wire::SetActiveProfileRequest;

use crate::state::AppState;

pub async fn handle(
    State(state): State<AppState>,
    Json(request): Json<SetActiveProfileRequest>,
) -> Response {
    match set_active_profile::execute(
        set_active_profile::SetActiveProfile { request },
        &state.database,
    )
    .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => set_active_error(&error),
    }
}

fn set_active_error(error: &set_active_profile::Error) -> Response {
    match error {
        set_active_profile::Error::ProfileNotFound { .. } => {
            (StatusCode::NOT_FOUND, error.to_string()).into_response()
        }
        set_active_profile::Error::Unexpected(_) => {
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
