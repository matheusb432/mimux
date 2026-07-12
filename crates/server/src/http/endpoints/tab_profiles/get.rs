//! GET /tab-profiles: thin HTTP adapter over the application query.

use application::tab_profiles::get::GetTabProfiles;
use axum::{
    Json,
    extract::State,
    response::{IntoResponse, Response},
};
use cqrsy::{Handle, Sender};

pub async fn handle<H>(State(handler): State<H>) -> Response
where
    H: Sender<GetTabProfiles> + Handle,
{
    let config = handler.send(GetTabProfiles).await;
    Json(config).into_response()
}
