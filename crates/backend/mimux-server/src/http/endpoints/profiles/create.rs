use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use mimux_application::profiles::create_profile;

use crate::state::AppState;

pub async fn handle(
    State(state): State<AppState>,
    Json(request): Json<mimux_wire::CreateProfileRequest>,
) -> Response {
    match create_profile::execute(create_profile::CreateProfile { request }, &state.database).await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => create_error(&error),
    }
}

fn create_error(error: &create_profile::Error) -> Response {
    match error {
        create_profile::Error::InvalidProfileName(_) => {
            (StatusCode::BAD_REQUEST, error.to_string()).into_response()
        }
        create_profile::Error::AlreadyExists { .. } => {
            (StatusCode::CONFLICT, error.to_string()).into_response()
        }
        create_profile::Error::Unexpected(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
