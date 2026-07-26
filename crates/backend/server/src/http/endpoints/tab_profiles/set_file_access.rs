use application::tab_profiles::set_tab_profile_file_access;
use axum::{
    Json,
    extract::{Path, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use wire::SetTabProfileFileAccessRequest;

use crate::state::AppState;

pub async fn handle(
    State(state): State<AppState>,
    Path(profile): Path<String>,
    request: Result<Json<SetTabProfileFileAccessRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(error) => return (StatusCode::BAD_REQUEST, error.to_string()).into_response(),
    };

    match set_tab_profile_file_access::execute(
        set_tab_profile_file_access::SetTabProfileFileAccess { profile, request },
        &state.database,
    )
    .await
    {
        Ok(profiles) => Json(wire::TabProfilesDto::from(&profiles)).into_response(),
        Err(error) => set_file_access_error(&error),
    }
}

fn set_file_access_error(error: &set_tab_profile_file_access::Error) -> Response {
    match error {
        set_tab_profile_file_access::Error::ProfileNotFound { .. } => {
            (StatusCode::NOT_FOUND, error.to_string()).into_response()
        }
        set_tab_profile_file_access::Error::Unexpected(_) => {
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
