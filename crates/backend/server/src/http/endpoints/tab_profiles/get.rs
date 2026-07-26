use application::tab_profiles::get_tab_profiles;
use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};

use crate::state::AppState;

pub async fn handle(State(state): State<AppState>) -> Response {
    match get_tab_profiles::execute(get_tab_profiles::GetTabProfiles, &state.database).await {
        Ok(profiles) => Json(wire::TabProfilesDto::from(&profiles)).into_response(),
        Err(get_tab_profiles::Error::Unexpected(_)) => {
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
