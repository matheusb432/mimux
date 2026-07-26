use application::tab_profiles::create_tab_profile;
use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};

use crate::state::AppState;

pub async fn handle(
    State(state): State<AppState>,
    Json(request): Json<wire::CreateTabProfileRequest>,
) -> Response {
    match create_tab_profile::execute(
        create_tab_profile::CreateTabProfile { request },
        &state.database,
    )
    .await
    {
        Ok(profiles) => Json(wire::TabProfilesDto::from(&profiles)).into_response(),
        Err(error) => create_error(&error),
    }
}

fn create_error(error: &create_tab_profile::Error) -> Response {
    match error {
        create_tab_profile::Error::InvalidProfileName(_) => {
            (StatusCode::BAD_REQUEST, error.to_string()).into_response()
        }
        create_tab_profile::Error::AlreadyExists { .. } => {
            (StatusCode::CONFLICT, error.to_string()).into_response()
        }
        create_tab_profile::Error::Unexpected(_) => {
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
