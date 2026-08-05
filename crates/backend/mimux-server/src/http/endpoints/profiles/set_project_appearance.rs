use axum::{
    Json,
    extract::{Path, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use mimux_application::profiles::set_profile_project_appearance;
use mimux_wire::SetProfileProjectAppearanceRequest;

use crate::state::AppState;

pub async fn handle(
    State(state): State<AppState>,
    Path((profile_name, project_session_name)): Path<(String, String)>,
    request: Result<Json<SetProfileProjectAppearanceRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(error) => return (StatusCode::BAD_REQUEST, error.to_string()).into_response(),
    };

    match set_profile_project_appearance::execute(
        set_profile_project_appearance::SetProfileProjectAppearance {
            profile_name,
            project_session_name,
            request,
        },
        &state.database,
    )
    .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => set_project_appearance_error(&error),
    }
}

fn set_project_appearance_error(error: &set_profile_project_appearance::Error) -> Response {
    match error {
        set_profile_project_appearance::Error::InvalidAppearance(_) => {
            (StatusCode::BAD_REQUEST, error.to_string()).into_response()
        }
        set_profile_project_appearance::Error::ProjectNotFound { .. } => {
            (StatusCode::NOT_FOUND, error.to_string()).into_response()
        }
        set_profile_project_appearance::Error::Unexpected(_) => {
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
