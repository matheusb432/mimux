use application::tab_profiles::add_profile_tabs;
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};

use crate::state::AppState;

pub async fn handle(
    State(state): State<AppState>,
    Path(profile): Path<String>,
    Json(request): Json<wire::AddProfileTabsRequest>,
) -> Response {
    match add_profile_tabs::execute(
        add_profile_tabs::AddProfileTabs { profile, request },
        &state.database,
    )
    .await
    {
        Ok(profiles) => Json(wire::TabProfilesDto::from(&profiles)).into_response(),
        Err(error) => add_profile_tabs_error(&error),
    }
}

fn add_profile_tabs_error(error: &add_profile_tabs::Error) -> Response {
    match error {
        add_profile_tabs::Error::InvalidTab { .. } => {
            (StatusCode::BAD_REQUEST, error.to_string()).into_response()
        }
        add_profile_tabs::Error::ProfileNotFound(_) => {
            (StatusCode::NOT_FOUND, error.to_string()).into_response()
        }
        add_profile_tabs::Error::Unexpected(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
