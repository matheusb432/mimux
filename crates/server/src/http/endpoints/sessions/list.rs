//! `/sessions`: thin HTTP adapter over the application `GetSessions` query.

use application::sessions::list::GetSessions;
use axum::{
    Json,
    extract::State,
    response::{IntoResponse, Response},
};
use cqrsy::{Handle, Sender};

pub async fn handle<H>(State(handler): State<H>) -> Response
where
    H: Sender<GetSessions> + Handle,
{
    let sessions = handler.send(GetSessions).await;
    Json(sessions).into_response()
}
