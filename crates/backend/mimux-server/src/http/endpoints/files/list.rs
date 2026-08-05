use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use mimux_application::files::list_directory::{
    self, DirectoryEntry, DirectoryEntryKind, DirectoryListing, Error, ListDirectory,
};
use mimux_wire::{
    FileAccessRootDto, FileEntryDto, FileEntryKindDto, FileErrorDto, FileListingV2Dto,
};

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
            list_directory::execute(
                ListDirectory { path },
                &database,
                projects.as_ref(),
                &file_system,
            )
            .await
        })
        .await
    {
        Ok(Ok(listing)) => Json(listing_dto(listing)).into_response(),
        Ok(Err(error)) => list_error(&error),
        Err(blocking::Error::Overloaded) => fs_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "file service is busy",
            q.path.as_deref().unwrap_or_default(),
        ),
        Err(blocking::Error::Join(error)) => {
            eprintln!("mimux-server: file listing worker failed: {error}");
            fs_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal server error",
                q.path.as_deref().unwrap_or_default(),
            )
        }
    };
    with_api_version_v2(response)
}

pub(super) fn list_error(error: &Error) -> Response {
    let status = match error {
        Error::NoHomeDirectory | Error::Unexpected { .. } | Error::Database { .. } => {
            StatusCode::INTERNAL_SERVER_ERROR
        }
        Error::PathMustBeAbsolute { .. } | Error::NotDirectory { .. } => StatusCode::BAD_REQUEST,
        Error::NotFound { .. } => StatusCode::NOT_FOUND,
        Error::PermissionDenied { .. } | Error::AccessDenied { .. } => StatusCode::FORBIDDEN,
        Error::ProjectSourceUnavailable { .. } => StatusCode::SERVICE_UNAVAILABLE,
    };
    if status == StatusCode::INTERNAL_SERVER_ERROR {
        eprintln!("mimux-server: file listing failed: {error}");
        fs_error(status, "internal server error", error.path())
    } else {
        fs_error(status, error.to_string(), error.path())
    }
}

fn listing_dto(listing: DirectoryListing) -> FileListingV2Dto {
    match listing {
        DirectoryListing::ProfileRoot { roots } => FileListingV2Dto::ProfileRoot {
            roots: roots.into_iter().map(root_dto).collect(),
        },
        DirectoryListing::Directory {
            path,
            parent,
            root,
            entries,
        } => FileListingV2Dto::Directory {
            path: path.to_string_lossy().into_owned(),
            parent: parent.map(|path| path.to_string_lossy().into_owned()),
            root: root.map(root_dto),
            entries: entries.into_iter().map(entry_dto).collect(),
        },
    }
}

fn root_dto(root: mimux_application::files::list_directory::FileAccessRoot) -> FileAccessRootDto {
    FileAccessRootDto {
        label: root.label,
        path: root.path.to_string_lossy().into_owned(),
        project_session_name: Some(root.project_session_name.as_ref().to_string()),
    }
}

pub(super) fn entry_dto(entry: DirectoryEntry) -> FileEntryDto {
    let DirectoryEntry {
        name,
        kind,
        size,
        modified,
    } = entry;
    FileEntryDto {
        name,
        kind: entry_kind_dto(&kind),
        size,
        modified,
    }
}

fn entry_kind_dto(kind: &DirectoryEntryKind) -> FileEntryKindDto {
    match kind {
        DirectoryEntryKind::Directory => FileEntryKindDto::Dir,
        DirectoryEntryKind::File => FileEntryKindDto::File,
        DirectoryEntryKind::SymlinkDirectory => FileEntryKindDto::SymlinkDir,
        DirectoryEntryKind::SymlinkFile => FileEntryKindDto::SymlinkFile,
        DirectoryEntryKind::Other => FileEntryKindDto::Other,
    }
}

pub(super) fn fs_error(status: StatusCode, error: impl Into<String>, path: &str) -> Response {
    (
        status,
        Json(FileErrorDto {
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
        let response = list_error(&Error::Database {
            message: "database-secret".into(),
        });
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

        let body = to_bytes(response.into_body(), 1_024).await.unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        assert!(body.contains("internal server error"));
        assert!(!body.contains("database-secret"));
    }
}
