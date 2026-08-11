//! File HTTP endpoints.

use std::{future::Future, sync::Arc};

use axum::{
    Json,
    extract::{Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use const_format::concatcp;
use mimux_application::files::{
    list_directory::{
        self, DirectoryEntry, DirectoryEntryKind, DirectoryListing, FileAccessRoot, ListDirectory,
    },
    read_file::{self, ReadFile},
};
use mimux_wire::{
    FileAccessRootDto, FileEntryDto, FileEntryKindDto, FileListingV1Dto, FileListingV2Dto,
};
use serde::Deserialize;
use tokio::{
    sync::Semaphore,
    task::{JoinError, spawn_blocking},
};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    http::{
        error::{ApiError, endpoint_error_responses},
        route::ApiRoute,
    },
    state::AppState,
};

const API_VERSION_HEADER: &str = "x-mimux-files-api-version";
const API_VERSION_V2: &str = "2";
const FILE_OPERATION_CONCURRENCY_MAX: usize = 4;
const FILES_PATH: &str = "/fs";
const FILES_V2_PATH: &str = concatcp!(FILES_PATH, "/v2");
const FILES_TAG: &str = "files";

const LIST_FILES_V1_ROUTE: ApiRoute =
    ApiRoute::new(concatcp!(FILES_PATH, "/list"), "listFilesV1", FILES_TAG);
const READ_FILE_V1_ROUTE: ApiRoute =
    ApiRoute::new(concatcp!(FILES_PATH, "/read"), "readFileV1", FILES_TAG);
const CHECK_FILES_V2_COMPATIBILITY_ROUTE: ApiRoute = ApiRoute::new(
    concatcp!(FILES_V2_PATH, "/compatibility"),
    "checkFilesV2Compatibility",
    FILES_TAG,
);
const LIST_FILES_V2_ROUTE: ApiRoute =
    ApiRoute::new(concatcp!(FILES_V2_PATH, "/list"), "listFilesV2", FILES_TAG);
const READ_FILE_V2_ROUTE: ApiRoute =
    ApiRoute::new(concatcp!(FILES_V2_PATH, "/read"), "readFileV2", FILES_TAG);

#[derive(Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct PathQuery {
    #[serde(default)]
    path: Option<String>,
}

endpoint_error_responses! {
    ListFilesApiError,
    {
        BadRequest => BAD_REQUEST: "The path is invalid or is not a directory.",
        Forbidden => FORBIDDEN: "The active profile cannot access the path.",
        NotFound => NOT_FOUND: "The path does not exist.",
        ServiceUnavailable => SERVICE_UNAVAILABLE: "File access or project discovery is unavailable.",
    }
}

endpoint_error_responses! {
    ReadFileApiError,
    {
        BadRequest => BAD_REQUEST: "The path is missing, invalid, or is not a file.",
        Forbidden => FORBIDDEN: "The active profile cannot access the path.",
        NotFound => NOT_FOUND: "The path does not exist.",
        PayloadTooLarge => PAYLOAD_TOO_LARGE: "The file exceeds the viewer size limit.",
        ServiceUnavailable => SERVICE_UNAVAILABLE: "File access or project discovery is unavailable.",
    }
}

pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(routes!(list_v1))
        .routes(routes!(read_v1))
        .routes(routes!(compatibility_v2))
        .routes(routes!(list_v2))
        .routes(routes!(read_v2))
}

#[utoipa::path(
    get,
    path = LIST_FILES_V1_ROUTE.path(),
    operation_id = LIST_FILES_V1_ROUTE.operation_id(),
    params(PathQuery),
    responses(
        (status = 200, description = "The requested directory listing.", body = FileListingV1Dto),
        ListFilesApiError,
    ),
    tag = LIST_FILES_V1_ROUTE.tag(),
)]
async fn list_v1(State(state): State<AppState>, Query(query): Query<PathQuery>) -> Response {
    let file_system = state.file_system;
    let database = state.database.clone();
    let projects = state.projects.clone();
    let admission = state.file_operations.clone();
    let path = query.path.clone();
    match admission
        .run(move || async move {
            list_directory::execute(ListDirectory { path }, &database, &projects, &file_system)
                .await
        })
        .await
    {
        Ok(Ok(listing)) => Json(listing_v1_dto(listing)).into_response(),
        Ok(Err(error)) => list_directory_error(&error).into_response(),
        Err(FileOperationError::Overloaded) => ApiError::with_path(
            StatusCode::SERVICE_UNAVAILABLE,
            "file service is busy",
            query.path.as_deref().unwrap_or_default(),
        )
        .into_response(),
        Err(FileOperationError::Join(error)) => {
            eprintln!("mimux-server: file listing worker failed: {error}");
            ApiError::with_path(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal server error",
                query.path.as_deref().unwrap_or_default(),
            )
            .into_response()
        }
    }
}

#[utoipa::path(
    get,
    path = READ_FILE_V1_ROUTE.path(),
    operation_id = READ_FILE_V1_ROUTE.operation_id(),
    params(PathQuery),
    responses(
        (status = 200, description = "The requested file with its detected content type.", body = Vec<u8>, content_type = "application/octet-stream"),
        ReadFileApiError,
    ),
    tag = READ_FILE_V1_ROUTE.tag(),
)]
async fn read_v1(State(state): State<AppState>, Query(query): Query<PathQuery>) -> Response {
    read_response(state, query).await
}

#[utoipa::path(
    get,
    path = CHECK_FILES_V2_COMPATIBILITY_ROUTE.path(),
    operation_id = CHECK_FILES_V2_COMPATIBILITY_ROUTE.operation_id(),
    responses(
        (status = 204, description = "The version 2 file API is available.", headers(
            ("x-mimux-files-api-version" = String, description = "Selected file API version.")
        )),
    ),
    tag = CHECK_FILES_V2_COMPATIBILITY_ROUTE.tag(),
)]
async fn compatibility_v2() -> Response {
    with_api_version_v2(StatusCode::NO_CONTENT.into_response())
}

#[utoipa::path(
    get,
    path = LIST_FILES_V2_ROUTE.path(),
    operation_id = LIST_FILES_V2_ROUTE.operation_id(),
    params(PathQuery),
    responses(
        (status = 200, description = "The active profile roots or requested directory listing.", body = FileListingV2Dto, headers(
            ("x-mimux-files-api-version" = String, description = "Selected file API version.")
        )),
        ListFilesApiError,
    ),
    tag = LIST_FILES_V2_ROUTE.tag(),
)]
async fn list_v2(State(state): State<AppState>, Query(query): Query<PathQuery>) -> Response {
    let file_system = state.file_system;
    let database = state.database.clone();
    let projects = state.projects.clone();
    let admission = state.file_operations.clone();
    let path = query.path.clone();
    let response = match admission
        .run(move || async move {
            list_directory::execute(ListDirectory { path }, &database, &projects, &file_system)
                .await
        })
        .await
    {
        Ok(Ok(listing)) => Json(listing_v2_dto(listing)).into_response(),
        Ok(Err(error)) => list_directory_error(&error).into_response(),
        Err(FileOperationError::Overloaded) => ApiError::with_path(
            StatusCode::SERVICE_UNAVAILABLE,
            "file service is busy",
            query.path.as_deref().unwrap_or_default(),
        )
        .into_response(),
        Err(FileOperationError::Join(error)) => {
            eprintln!("mimux-server: file listing worker failed: {error}");
            ApiError::with_path(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal server error",
                query.path.as_deref().unwrap_or_default(),
            )
            .into_response()
        }
    };
    with_api_version_v2(response)
}

#[utoipa::path(
    get,
    path = READ_FILE_V2_ROUTE.path(),
    operation_id = READ_FILE_V2_ROUTE.operation_id(),
    params(PathQuery),
    responses(
        (status = 200, description = "The requested file with its detected content type.", body = Vec<u8>, content_type = "application/octet-stream", headers(
            ("x-mimux-files-api-version" = String, description = "Selected file API version.")
        )),
        ReadFileApiError,
    ),
    tag = READ_FILE_V2_ROUTE.tag(),
)]
async fn read_v2(State(state): State<AppState>, Query(query): Query<PathQuery>) -> Response {
    read_response(state, query).await
}

async fn read_response(state: AppState, query: PathQuery) -> Response {
    let file_system = state.file_system;
    let database = state.database.clone();
    let projects = state.projects.clone();
    let admission = state.file_operations.clone();
    let path = query.path.clone();
    let response = match admission
        .run(move || async move {
            read_file::execute(ReadFile { path }, &database, &projects, &file_system).await
        })
        .await
    {
        Ok(Ok(file)) => ([(header::CONTENT_TYPE, file.content_type)], file.bytes).into_response(),
        Ok(Err(error)) => read_file_error(&error).into_response(),
        Err(FileOperationError::Overloaded) => ApiError::with_path(
            StatusCode::SERVICE_UNAVAILABLE,
            "file service is busy",
            query.path.as_deref().unwrap_or_default(),
        )
        .into_response(),
        Err(FileOperationError::Join(error)) => {
            eprintln!("mimux-server: file read worker failed: {error}");
            ApiError::with_path(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal server error",
                query.path.as_deref().unwrap_or_default(),
            )
            .into_response()
        }
    };
    with_api_version_v2(response)
}

fn with_api_version_v2(mut response: Response) -> Response {
    response.headers_mut().insert(
        axum::http::HeaderName::from_static(API_VERSION_HEADER),
        axum::http::HeaderValue::from_static(API_VERSION_V2),
    );
    response
}

fn list_directory_error(error: &list_directory::Error) -> ApiError {
    let status = match error {
        list_directory::Error::NoHomeDirectory
        | list_directory::Error::Unexpected { .. }
        | list_directory::Error::Database { .. } => StatusCode::INTERNAL_SERVER_ERROR,
        list_directory::Error::PathMustBeAbsolute { .. }
        | list_directory::Error::NotDirectory { .. } => StatusCode::BAD_REQUEST,
        list_directory::Error::NotFound { .. } => StatusCode::NOT_FOUND,
        list_directory::Error::PermissionDenied { .. }
        | list_directory::Error::AccessDenied { .. } => StatusCode::FORBIDDEN,
        list_directory::Error::ProjectSourceUnavailable { .. } => StatusCode::SERVICE_UNAVAILABLE,
    };
    if status == StatusCode::INTERNAL_SERVER_ERROR {
        eprintln!("mimux-server: file listing failed: {error}");
        ApiError::with_path(status, "internal server error", error.path())
    } else {
        ApiError::with_path(status, error.to_string(), error.path())
    }
}

fn read_file_error(error: &read_file::Error) -> ApiError {
    let status = match error {
        read_file::Error::MissingPath
        | read_file::Error::PathMustBeAbsolute { .. }
        | read_file::Error::NotFile { .. } => StatusCode::BAD_REQUEST,
        read_file::Error::NotFound { .. } => StatusCode::NOT_FOUND,
        read_file::Error::PermissionDenied { .. } | read_file::Error::AccessDenied { .. } => {
            StatusCode::FORBIDDEN
        }
        read_file::Error::TooLarge { .. } => StatusCode::PAYLOAD_TOO_LARGE,
        read_file::Error::ProjectSourceUnavailable { .. } => StatusCode::SERVICE_UNAVAILABLE,
        read_file::Error::Unexpected { .. } | read_file::Error::Database { .. } => {
            StatusCode::INTERNAL_SERVER_ERROR
        }
    };
    if status == StatusCode::INTERNAL_SERVER_ERROR {
        eprintln!("mimux-server: file read failed: {error}");
        ApiError::with_path(status, "internal server error", error.path())
    } else {
        ApiError::with_path(status, error.to_string(), error.path())
    }
}

fn listing_v1_dto(listing: DirectoryListing) -> FileListingV1Dto {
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

fn listing_v2_dto(listing: DirectoryListing) -> FileListingV2Dto {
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

fn root_dto(root: FileAccessRoot) -> FileAccessRootDto {
    FileAccessRootDto {
        label: root.label,
        path: root.path.to_string_lossy().into_owned(),
        project_session_name: Some(root.project_session_name.as_ref().to_string()),
    }
}

fn entry_dto(entry: DirectoryEntry) -> FileEntryDto {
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

#[derive(Clone)]
pub(crate) struct FileOperationAdmission {
    permits: Arc<Semaphore>,
}

impl Default for FileOperationAdmission {
    fn default() -> Self {
        Self::new(FILE_OPERATION_CONCURRENCY_MAX)
    }
}

impl FileOperationAdmission {
    fn new(permit_count: usize) -> Self {
        assert!(permit_count > 0, "file operation permits must be nonzero");
        Self {
            permits: Arc::new(Semaphore::new(permit_count)),
        }
    }

    async fn run<F, Fut, T>(&self, operation: F) -> Result<T, FileOperationError>
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = T> + 'static,
        T: Send + 'static,
    {
        let permit = self
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| FileOperationError::Overloaded)?;
        let runtime = tokio::runtime::Handle::current();
        spawn_blocking(move || {
            let _permit = permit;
            runtime.block_on(operation())
        })
        .await
        .map_err(FileOperationError::Join)
    }
}

#[derive(Debug)]
enum FileOperationError {
    Overloaded,
    Join(JoinError),
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Arc, Condvar, Mutex, mpsc},
        time::Duration,
    };

    use axum::body::to_bytes;
    use mimux_wire::ApiErrorBody;

    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn saturated_admission_rejects_without_queueing_or_waiting() {
        let admission = FileOperationAdmission::new(1);
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let (started_tx, started_rx) = mpsc::channel();
        let first_admission = admission.clone();
        let first_release = release.clone();
        let first = tokio::spawn(async move {
            first_admission
                .run(move || async move {
                    started_tx.send(()).unwrap();
                    let (lock, condition) = &*first_release;
                    let released = lock.lock().unwrap();
                    drop(
                        condition
                            .wait_while(released, |released| !*released)
                            .unwrap(),
                    );
                })
                .await
        });
        started_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("first operation acquired the only permit");

        let second = tokio::time::timeout(Duration::from_secs(1), admission.run(|| async {}))
            .await
            .expect("saturated admission did not wait for the held permit");

        assert!(matches!(second, Err(FileOperationError::Overloaded)));

        let (lock, condition) = &*release;
        *lock.lock().unwrap() = true;
        condition.notify_one();
        first.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn list_internal_errors_do_not_expose_diagnostic_details() {
        let response = list_directory_error(&list_directory::Error::Database {
            message: "database-secret".into(),
        })
        .into_response();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

        let body = to_bytes(response.into_body(), 1_024).await.unwrap();
        let body: ApiErrorBody = serde_json::from_slice(&body).unwrap();
        assert_eq!(body.error, "internal server error");
        assert_eq!(body.path.as_deref(), Some(""));
        assert!(!body.error.contains("database-secret"));
    }

    #[tokio::test]
    async fn read_internal_errors_do_not_expose_diagnostic_details() {
        let response = read_file_error(&read_file::Error::Unexpected {
            path: "/secret/path".into(),
            message: "filesystem-secret".into(),
        })
        .into_response();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

        let body = to_bytes(response.into_body(), 1_024).await.unwrap();
        let body: ApiErrorBody = serde_json::from_slice(&body).unwrap();
        assert_eq!(body.error, "internal server error");
        assert_eq!(body.path.as_deref(), Some("/secret/path"));
        assert!(!body.error.contains("filesystem-secret"));
    }
}
