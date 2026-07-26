use application::tab_profiles::delete_tab_profile_tab;
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};

use crate::state::AppState;

pub async fn handle(
    State(state): State<AppState>,
    Path((profile, tab)): Path<(String, String)>,
) -> Response {
    match delete_tab_profile_tab::execute(
        delete_tab_profile_tab::DeleteTabProfileTab { profile, tab },
        &state.database,
    )
    .await
    {
        Ok(profiles) => Json(wire::TabProfilesDto::from(&profiles)).into_response(),
        Err(error) => delete_tab_error(&error),
    }
}

fn delete_tab_error(error: &delete_tab_profile_tab::Error) -> Response {
    match error {
        delete_tab_profile_tab::Error::TabNotFound { .. } => {
            (StatusCode::NOT_FOUND, error.to_string()).into_response()
        }
        delete_tab_profile_tab::Error::Unexpected(_) => {
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
