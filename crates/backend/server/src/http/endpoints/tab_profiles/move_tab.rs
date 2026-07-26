use application::tab_profiles::move_tab_profile_tab;
use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use wire::MoveTabProfileTabRequest;

use crate::state::AppState;

pub async fn handle(
    State(state): State<AppState>,
    Json(request): Json<MoveTabProfileTabRequest>,
) -> Response {
    match move_tab_profile_tab::execute(
        move_tab_profile_tab::MoveTabProfileTab { request },
        &state.database,
    )
    .await
    {
        Ok(profiles) => Json(wire::TabProfilesDto::from(&profiles)).into_response(),
        Err(error) => move_tab_error(&error),
    }
}

fn move_tab_error(error: &move_tab_profile_tab::Error) -> Response {
    match error {
        move_tab_profile_tab::Error::TabNotFound { .. } => {
            (StatusCode::NOT_FOUND, error.to_string()).into_response()
        }
        move_tab_profile_tab::Error::Conflict => {
            (StatusCode::CONFLICT, error.to_string()).into_response()
        }
        move_tab_profile_tab::Error::Unexpected(_) => {
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
