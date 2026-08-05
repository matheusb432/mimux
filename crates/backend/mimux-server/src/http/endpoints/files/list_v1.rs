use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use mimux_application::files::list_directory::{self, DirectoryListing, ListDirectory};
use mimux_wire::FileListingV1Dto;

use super::{
    PathQuery, blocking,
    list::{entry_dto, fs_error, list_error},
};
use crate::state::AppState;

pub async fn handle(State(state): State<AppState>, Query(query): Query<PathQuery>) -> Response {
    let file_system = state.file_system;
    let database = state.database.clone();
    let projects = state.projects.clone();
    let admission = state.file_operations.clone();
    let path = query.path.clone();
    match admission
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
            query.path.as_deref().unwrap_or_default(),
        ),
        Err(blocking::Error::Join(error)) => {
            eprintln!("mimux-server: file listing worker failed: {error}");
            fs_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal server error",
                query.path.as_deref().unwrap_or_default(),
            )
        }
    }
}

fn listing_dto(listing: DirectoryListing) -> FileListingV1Dto {
    match listing {
        DirectoryListing::ProfileRoot { .. } => FileListingV1Dto {
            path: "/".to_string(),
            parent: None,
            entries: Vec::new(),
        },
        DirectoryListing::Directory {
            path,
            parent,
            entries,
            ..
        } => FileListingV1Dto {
            path: path.to_string_lossy().into_owned(),
            parent: parent.map(|path| path.to_string_lossy().into_owned()),
            entries: entries.into_iter().map(entry_dto).collect(),
        },
    }
}
