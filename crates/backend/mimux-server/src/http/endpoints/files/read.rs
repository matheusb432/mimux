use axum::{
    extract::{Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use mimux_application::files::read_file::{self, Error, ReadFile};
use mimux_wire::FileErrorDto;

use super::{PathQuery, blocking, with_api_version_v2};
use crate::state::AppState;

pub async fn handle(State(state): State<AppState>, Query(q): Query<PathQuery>) -> Response {
    let file_system = state.file_system;
    let database = state.database.clone();
    let projects = state.projects.clone();
    let admission = state.file_operations.clone();
    let path = q.path.clone();
    let response = match admission
        .run(move || async move {
            read_file::execute(
                ReadFile { path },
                &database,
                projects.as_ref(),
                &file_system,
            )
            .await
        })
        .await
    {
        Ok(Ok(file)) => ([(header::CONTENT_TYPE, file.content_type)], file.bytes).into_response(),
        Ok(Err(error)) => read_error(&error),
        Err(blocking::Error::Overloaded) => fs_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "file service is busy",
            q.path.as_deref().unwrap_or_default(),
        ),
        Err(blocking::Error::Join(error)) => {
            eprintln!("mimux-server: file read worker failed: {error}");
            fs_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal server error",
                q.path.as_deref().unwrap_or_default(),
            )
        }
    };
    with_api_version_v2(response)
}

fn read_error(error: &Error) -> Response {
    let status = match error {
        Error::MissingPath | Error::PathMustBeAbsolute { .. } | Error::NotFile { .. } => {
            StatusCode::BAD_REQUEST
        }
        Error::NotFound { .. } => StatusCode::NOT_FOUND,
        Error::PermissionDenied { .. } | Error::AccessDenied { .. } => StatusCode::FORBIDDEN,
        Error::TooLarge { .. } => StatusCode::PAYLOAD_TOO_LARGE,
        Error::ProjectSourceUnavailable { .. } => StatusCode::SERVICE_UNAVAILABLE,
        Error::Unexpected { .. } | Error::Database { .. } => StatusCode::INTERNAL_SERVER_ERROR,
    };
    if status == StatusCode::INTERNAL_SERVER_ERROR {
        eprintln!("mimux-server: file read failed: {error}");
        fs_error(status, "internal server error", error.path())
    } else {
        fs_error(status, error.to_string(), error.path())
    }
}

fn fs_error(status: StatusCode, error: impl Into<String>, path: &str) -> Response {
    (
        status,
        axum::Json(FileErrorDto {
            error: error.into(),
            path: path.to_string(),
        }),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use axum::body::to_bytes;

    use super::*;

    #[tokio::test]
    async fn internal_errors_do_not_expose_diagnostic_details() {
        let response = read_error(&Error::Unexpected {
            path: "/secret/path".into(),
            message: "filesystem-secret".into(),
        });
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

        let body = to_bytes(response.into_body(), 1_024).await.unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        assert!(body.contains("internal server error"));
        assert!(!body.contains("filesystem-secret"));
    }
}
