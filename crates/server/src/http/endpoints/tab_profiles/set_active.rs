//! POST /tab-profiles/active: thin HTTP adapter over the set-active command.

use application::tab_profiles::set_active::{SetActiveTabProfile, SetActiveTabProfileError};
use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use cqrsy::{Handle, Sender};
use wire::SetActiveProfile;

pub async fn handle<H>(State(handler): State<H>, Json(body): Json<SetActiveProfile>) -> Response
where
    H: Sender<SetActiveTabProfile> + Handle,
{
    match handler
        .send(SetActiveTabProfile {
            profile: body.profile,
        })
        .await
    {
        Ok(config) => Json(config).into_response(),
        Err(error) => set_active_error(&error),
    }
}

fn set_active_error(error: &SetActiveTabProfileError) -> Response {
    match error {
        SetActiveTabProfileError::ProfileNotFound { .. } => StatusCode::NOT_FOUND.into_response(),
        SetActiveTabProfileError::Unexpected(_) => {
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
