use application::tab_profiles::set_active_tab_profile;
use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use wire::SetActiveTabProfileRequest;

use crate::state::AppState;

pub async fn handle(
    State(state): State<AppState>,
    Json(request): Json<SetActiveTabProfileRequest>,
) -> Response {
    match set_active_tab_profile::execute(
        set_active_tab_profile::SetActiveTabProfile { request },
        &state.database,
    )
    .await
    {
        Ok(profiles) => Json(wire::TabProfilesDto::from(&profiles)).into_response(),
        Err(error) => set_active_error(&error),
    }
}

fn set_active_error(error: &set_active_tab_profile::Error) -> Response {
    match error {
        set_active_tab_profile::Error::ProfileNotFound { .. } => {
            (StatusCode::NOT_FOUND, error.to_string()).into_response()
        }
        set_active_tab_profile::Error::Unexpected(_) => {
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
