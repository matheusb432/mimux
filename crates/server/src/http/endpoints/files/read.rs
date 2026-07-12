//! GET /fs/read: thin HTTP adapter over the application file read query.

use application::files::read::{ReadFile, ReadFileError};
use axum::{
    extract::{Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use cqrsy::{Handle, Sender};
use wire::FsError;

use super::PathQuery;

pub async fn handle<H>(State(handler): State<H>, Query(q): Query<PathQuery>) -> Response
where
    H: Sender<ReadFile> + Handle,
{
    match handler.send(ReadFile { path: q.path }).await {
        Ok(file) => ([(header::CONTENT_TYPE, file.content_type)], file.bytes).into_response(),
        Err(err) => read_error(&err),
    }
}

fn read_error(error: &ReadFileError) -> Response {
    let status = match error {
        ReadFileError::MissingPath
        | ReadFileError::PathMustBeAbsolute { .. }
        | ReadFileError::NotFile { .. } => StatusCode::BAD_REQUEST,
        ReadFileError::NotFound { .. } => StatusCode::NOT_FOUND,
        ReadFileError::PermissionDenied { .. } => StatusCode::FORBIDDEN,
        ReadFileError::TooLarge { .. } => StatusCode::PAYLOAD_TOO_LARGE,
        ReadFileError::Unexpected { .. } => StatusCode::INTERNAL_SERVER_ERROR,
    };
    fs_error(status, error.to_string(), error.path())
}

fn fs_error(status: StatusCode, error: impl Into<String>, path: &str) -> Response {
    (
        status,
        axum::Json(FsError {
            error: error.into(),
            path: path.to_string(),
        }),
    )
        .into_response()
}
