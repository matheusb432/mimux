//! GET /fs/list: thin HTTP adapter over the application directory listing query.

use application::files::list::{ListDir, ListDirError};
use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use cqrsy::{Handle, Sender};
use wire::FsError;

use super::PathQuery;

pub async fn handle<H>(State(handler): State<H>, Query(q): Query<PathQuery>) -> Response
where
    H: Sender<ListDir> + Handle,
{
    match handler.send(ListDir { path: q.path }).await {
        Ok(listing) => Json(listing).into_response(),
        Err(err) => list_error(&err),
    }
}

fn list_error(error: &ListDirError) -> Response {
    let status = match error {
        ListDirError::NoHomeDirectory | ListDirError::Unexpected { .. } => {
            StatusCode::INTERNAL_SERVER_ERROR
        }
        ListDirError::PathMustBeAbsolute { .. } | ListDirError::NotDirectory { .. } => {
            StatusCode::BAD_REQUEST
        }
        ListDirError::NotFound { .. } => StatusCode::NOT_FOUND,
        ListDirError::PermissionDenied { .. } => StatusCode::FORBIDDEN,
    };
    fs_error(status, error.to_string(), error.path())
}

fn fs_error(status: StatusCode, error: impl Into<String>, path: &str) -> Response {
    (
        status,
        Json(FsError {
            error: error.into(),
            path: path.to_string(),
        }),
    )
        .into_response()
}
