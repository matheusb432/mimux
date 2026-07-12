//! POST /tab-profiles/active/tabs: thin HTTP adapter over the add-tab command.

use application::tab_profiles::add_tab::{AddActiveTab, AddActiveTabError};
use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use cqrsy::{Handle, Sender};
use wire::AddActiveTab as AddActiveTabBody;

pub async fn handle<H>(State(handler): State<H>, Json(body): Json<AddActiveTabBody>) -> Response
where
    H: Sender<AddActiveTab> + Handle,
{
    match handler.send(AddActiveTab { tab: body.tab }).await {
        Ok(config) => Json(config).into_response(),
        Err(error) => add_active_tab_error(&error),
    }
}

fn add_active_tab_error(error: &AddActiveTabError) -> Response {
    match error {
        AddActiveTabError::Unexpected(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
