use axum::{
    Json,
    extract::{Path, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use mimux_application::profiles::set_profile_file_access;
use mimux_wire::SetProfileFileAccessRequest;

use crate::state::AppState;

pub async fn handle(
    State(state): State<AppState>,
    Path(profile_name): Path<String>,
    request: Result<Json<SetProfileFileAccessRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(error) => return (StatusCode::BAD_REQUEST, error.to_string()).into_response(),
    };

    match set_profile_file_access::execute(
        set_profile_file_access::SetProfileFileAccess {
            profile_name,
            request,
        },
        &state.database,
    )
    .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => set_file_access_error(&error),
    }
}

fn set_file_access_error(error: &set_profile_file_access::Error) -> Response {
    match error {
        set_profile_file_access::Error::ProfileNotFound { .. } => {
            (StatusCode::NOT_FOUND, error.to_string()).into_response()
        }
        set_profile_file_access::Error::Unexpected(_) => {
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
