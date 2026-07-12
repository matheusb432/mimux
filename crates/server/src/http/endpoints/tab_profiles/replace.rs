//! PUT /tab-profiles: thin HTTP adapter over the replace command.

use application::tab_profiles::replace::{ReplaceTabProfiles, ReplaceTabProfilesError};
use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use cqrsy::{Handle, Sender};
use wire::TabProfilesConfig;

pub async fn handle<H>(State(handler): State<H>, Json(body): Json<TabProfilesConfig>) -> Response
where
    H: Sender<ReplaceTabProfiles> + Handle,
{
    match handler.send(ReplaceTabProfiles { config: body }).await {
        Ok(config) => Json(config).into_response(),
        Err(error) => replace_error(&error),
    }
}

fn replace_error(error: &ReplaceTabProfilesError) -> Response {
    match error {
        ReplaceTabProfilesError::DuplicateProfile { .. }
        | ReplaceTabProfilesError::UnknownActiveProfile { .. } => {
            (StatusCode::BAD_REQUEST, error.to_string()).into_response()
        }
        ReplaceTabProfilesError::Unexpected(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
