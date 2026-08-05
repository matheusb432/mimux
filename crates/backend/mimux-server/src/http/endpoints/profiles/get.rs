use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use mimux_application::profiles::get_profiles;

use crate::state::AppState;

pub async fn handle(State(state): State<AppState>) -> Response {
    match get_profiles::execute(get_profiles::GetProfiles, &state.database).await {
        Ok(profiles) => Json(mimux_wire::ProfilesDto::from(&profiles)).into_response(),
        Err(get_profiles::Error::Unexpected(_)) => {
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
