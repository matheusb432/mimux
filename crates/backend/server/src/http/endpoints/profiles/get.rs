use application::profiles::get_profiles;
use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};

use crate::state::AppState;

pub async fn handle(State(state): State<AppState>) -> Response {
    match get_profiles::execute(get_profiles::GetProfiles, &state.database).await {
        Ok(profiles) => Json(wire::ProfilesDto::from(&profiles)).into_response(),
        Err(get_profiles::Error::Unexpected(_)) => {
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
