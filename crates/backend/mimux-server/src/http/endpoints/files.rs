//! File HTTP endpoints.

use std::{future::Future, sync::Arc};

use axum::{
    Json,
    extract::{
        DefaultBodyLimit, Multipart, Query, State,
        multipart::{MultipartError, MultipartRejection},
    },
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use const_format::concatcp;
use mimux_application::files::{
    get_upload_file_constraints::{self, GetUploadFileConstraints, GetUploadFileConstraintsOk},
    list_directory::{
        self, DirectoryEntry, DirectoryEntryKind, DirectoryListing, ListDirectory,
        ProfileFileFilterRoot,
    },
    read_file::{self, ReadFile},
    upload_file::{self, UploadFile},
};
use mimux_models::{
    UploadDirectoryPath, UploadDirectoryPathError, UploadFileBytes, UploadFileBytesBuilder,
    UploadFileBytesError, UploadFileName, UploadFileNameError,
};
use mimux_wire::{
    FileEntryDto, FileEntryKindDto, FileListingDto, ListFilesApiError, ProfileFileFilterRootDto,
    ReadFileApiError, UploadFileApiError, UploadFileConstraintsDto, UploadFileRequest,
    UploadedFileDto,
};
use serde::Deserialize;
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore},
    task::{JoinError, spawn_blocking},
};
use utoipa_axum::{
    router::{OpenApiRouter, UtoipaMethodRouterExt},
    routes,
};

use crate::{
    http::{
        error::{ApiError, endpoint_error_responses},
        route::ApiRoute,
    },
    state::AppState,
};

const FILE_OPERATION_CONCURRENCY_MAX: usize = 4;
const UPLOAD_MULTIPART_OVERHEAD_BYTES_MAX: usize = 1024 * 1024;
const UPLOAD_REQUEST_BYTES_MAX: usize =
    UploadFileBytes::SIZE_BYTES_MAX + UPLOAD_MULTIPART_OVERHEAD_BYTES_MAX;
const FILES_PATH: &str = "/fs";
const FILES_TAG: &str = "files";

const LIST_FILES_ROUTE: ApiRoute =
    ApiRoute::new(concatcp!(FILES_PATH, "/list"), "listFiles", FILES_TAG);
const READ_FILE_ROUTE: ApiRoute =
    ApiRoute::new(concatcp!(FILES_PATH, "/read"), "readFile", FILES_TAG);
const UPLOAD_FILE_CONSTRAINTS_ROUTE: ApiRoute = ApiRoute::new(
    concatcp!(FILES_PATH, "/upload-constraints"),
    "getUploadFileConstraints",
    FILES_TAG,
);
const UPLOAD_FILE_ROUTE: ApiRoute =
    ApiRoute::new(concatcp!(FILES_PATH, "/upload"), "uploadFile", FILES_TAG);

#[derive(Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
struct PathQuery {
    #[serde(default)]
    path: Option<String>,
}

endpoint_error_responses! {
    ListFilesErrorResponses(ListFilesApiError) {
        BadRequest => BAD_REQUEST [
            PathMustBeAbsolute,
            NotDirectory,
        ],
        Forbidden => FORBIDDEN [AccessDenied],
        NotFound => NOT_FOUND [NotFound],
        ServiceUnavailable => SERVICE_UNAVAILABLE [
            FilterUnavailable,
            Busy,
        ],
        Internal => INTERNAL_SERVER_ERROR [Unexpected],
    }
}

endpoint_error_responses! {
    UploadFileErrorResponses(UploadFileApiError) {
        BadRequest => BAD_REQUEST [
            MissingPath,
            MissingFile,
            MissingFileName,
            InvalidMultipart,
            PathMustBeAbsolute,
            InvalidFileName,
            NotDirectory,
        ],
        Forbidden => FORBIDDEN [AccessDenied],
        NotFound => NOT_FOUND [NotFound],
        Conflict => CONFLICT [AlreadyExists],
        PayloadTooLarge => PAYLOAD_TOO_LARGE [TooLarge],
        UnsupportedMediaType => UNSUPPORTED_MEDIA_TYPE [ExtensionNotAllowed],
        ServiceUnavailable => SERVICE_UNAVAILABLE [Busy],
        Internal => INTERNAL_SERVER_ERROR [Unexpected],
    }
}

endpoint_error_responses! {
    ReadFileErrorResponses(ReadFileApiError) {
        BadRequest => BAD_REQUEST [
            MissingPath,
            PathMustBeAbsolute,
            NotFile,
        ],
        Forbidden => FORBIDDEN [AccessDenied],
        NotFound => NOT_FOUND [NotFound],
        PayloadTooLarge => PAYLOAD_TOO_LARGE [TooLarge],
        ServiceUnavailable => SERVICE_UNAVAILABLE [Busy],
        Internal => INTERNAL_SERVER_ERROR [Unexpected],
    }
}

pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(routes!(list))
        .routes(routes!(read))
        .routes(routes!(upload_constraints))
        .routes(routes!(upload).layer(DefaultBodyLimit::max(UPLOAD_REQUEST_BYTES_MAX)))
}

#[utoipa::path(
    get,
    path = LIST_FILES_ROUTE.path(),
    operation_id = LIST_FILES_ROUTE.operation_id(),
    params(PathQuery),
    responses(
        (status = 200, description = "The active profile filter or requested directory listing.", body = FileListingDto),
        ListFilesErrorResponses,
    ),
    tag = LIST_FILES_ROUTE.tag(),
)]
async fn list(State(state): State<AppState>, Query(query): Query<PathQuery>) -> Response {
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
        Ok(Ok(listing)) => Json(listing_dto(listing)).into_response(),
        Ok(Err(error)) => list_directory_error(&error).into_response(),
        Err(FileOperationError::Overloaded) => {
            ApiError::with_body(ListFilesApiError::Busy).into_response()
        }
        Err(FileOperationError::Join(error)) => {
            eprintln!("mimux-server: file listing worker failed: {error}");
            ApiError::with_body(ListFilesApiError::Unexpected).into_response()
        }
    }
}

#[utoipa::path(
    get,
    path = READ_FILE_ROUTE.path(),
    operation_id = READ_FILE_ROUTE.operation_id(),
    params(PathQuery),
    responses(
        (status = 200, description = "The requested file with its detected content type.", body = Vec<u8>, content_type = "application/octet-stream"),
        ReadFileErrorResponses,
    ),
    tag = READ_FILE_ROUTE.tag(),
)]
async fn read(State(state): State<AppState>, Query(query): Query<PathQuery>) -> Response {
    read_response(state, query).await
}

#[utoipa::path(
    get,
    path = UPLOAD_FILE_CONSTRAINTS_ROUTE.path(),
    operation_id = UPLOAD_FILE_CONSTRAINTS_ROUTE.operation_id(),
    responses(
        (status = 200, description = "The constraints enforced for file uploads.", body = UploadFileConstraintsDto),
        (status = 304, description = "The cached upload constraints are current."),
        (status = 500, description = "The upload constraints could not be represented as cache metadata."),
    ),
    tag = UPLOAD_FILE_CONSTRAINTS_ROUTE.tag(),
)]
async fn upload_constraints(request_headers: HeaderMap) -> Response {
    let constraints = get_upload_file_constraints::execute(GetUploadFileConstraints);
    let Some(etag) = upload_file_constraints_etag(&constraints) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let response_headers = upload_file_constraints_response_headers(etag.clone());
    if request_etag_matches(&request_headers, &etag) {
        return (StatusCode::NOT_MODIFIED, response_headers).into_response();
    }

    (
        response_headers,
        Json(UploadFileConstraintsDto {
            extensions_allowed: constraints
                .extensions_allowed
                .iter()
                .map(|extension| (*extension).to_owned())
                .collect(),
            size_bytes_max: constraints.size_bytes_max,
        }),
    )
        .into_response()
}

fn upload_file_constraints_etag(constraints: &GetUploadFileConstraintsOk) -> Option<HeaderValue> {
    let value = format!(
        "\"{}-{}\"",
        constraints.size_bytes_max,
        constraints.extensions_allowed.join(".")
    );
    HeaderValue::try_from(value).ok()
}

fn upload_file_constraints_response_headers(etag: HeaderValue) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-cache"),
    );
    headers.insert(header::ETAG, etag);
    headers
}

fn request_etag_matches(headers: &HeaderMap, etag: &HeaderValue) -> bool {
    let Ok(etag) = etag.to_str() else {
        return false;
    };
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .any(|candidate| candidate == "*" || candidate.trim_start_matches("W/") == etag)
}

#[utoipa::path(
    post,
    path = UPLOAD_FILE_ROUTE.path(),
    operation_id = UPLOAD_FILE_ROUTE.operation_id(),
    params(
        ("path" = String, Query, description = "Absolute destination directory.")
    ),
    request_body(content = UploadFileRequest, content_type = "multipart/form-data"),
    responses(
        (status = 201, description = "The uploaded file was created.", body = UploadedFileDto),
        UploadFileErrorResponses,
    ),
    tag = UPLOAD_FILE_ROUTE.tag(),
)]
async fn upload(
    State(state): State<AppState>,
    Query(query): Query<PathQuery>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Response {
    let admission = state.file_operations.clone();
    let Some(permit) = admission.try_acquire() else {
        return ApiError::with_body(UploadFileApiError::Busy).into_response();
    };
    let command = match upload_command(query.path, multipart).await {
        Ok(command) => command,
        Err(error) => return error.into_response(),
    };
    let file_system = state.file_system;
    match FileOperationAdmission::run_permitted(permit, move || async move {
        upload_file::execute(command, &file_system)
    })
    .await
    {
        Ok(Ok(uploaded)) => (
            StatusCode::CREATED,
            Json(UploadedFileDto {
                path: uploaded.path.to_string_lossy().into_owned(),
                size: uploaded.size,
            }),
        )
            .into_response(),
        Ok(Err(error)) => upload_file_error(&error).into_response(),
        Err(FileOperationError::Overloaded) => {
            ApiError::with_body(UploadFileApiError::Busy).into_response()
        }
        Err(FileOperationError::Join(error)) => {
            eprintln!("mimux-server: file upload worker failed: {error}");
            ApiError::with_body(UploadFileApiError::Unexpected).into_response()
        }
    }
}

async fn upload_command(
    path: Option<String>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<UploadFile, ApiError<UploadFileApiError>> {
    let path = path.ok_or_else(|| ApiError::with_body(UploadFileApiError::MissingPath))?;
    let directory = UploadDirectoryPath::try_new(path).map_err(upload_directory_path_error)?;
    let request = upload_request(multipart).await?;
    let (file_name, file_bytes) = request.into_parts();

    Ok(UploadFile::new(directory, file_name, file_bytes))
}

async fn upload_request(
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<UploadFileRequest, ApiError<UploadFileApiError>> {
    let mut multipart =
        multipart.map_err(|_| ApiError::with_body(UploadFileApiError::InvalidMultipart))?;
    let request = {
        let Some(mut field) = multipart
            .next_field()
            .await
            .map_err(|error| multipart_api_error(&error))?
        else {
            return Err(ApiError::with_body(UploadFileApiError::MissingFile));
        };
        if field.name() != Some("file") {
            return Err(ApiError::with_body(UploadFileApiError::InvalidMultipart));
        }
        let file_name = field
            .file_name()
            .map(str::to_owned)
            .ok_or_else(|| ApiError::with_body(UploadFileApiError::MissingFileName))?;
        let file_name = UploadFileName::try_new(file_name).map_err(upload_file_name_error)?;
        let mut file_bytes = UploadFileBytesBuilder::new();
        while let Some(chunk) = field
            .chunk()
            .await
            .map_err(|error| multipart_api_error(&error))?
        {
            file_bytes
                .try_extend_from_slice(&chunk)
                .map_err(upload_file_bytes_error)?;
        }
        UploadFileRequest::new(file_name, file_bytes.finish())
    };
    if multipart
        .next_field()
        .await
        .map_err(|error| multipart_api_error(&error))?
        .is_some()
    {
        return Err(ApiError::with_body(UploadFileApiError::InvalidMultipart));
    }

    Ok(request)
}

fn multipart_api_error(error: &MultipartError) -> ApiError<UploadFileApiError> {
    if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
        return ApiError::with_body(UploadFileApiError::TooLarge {
            max_size: UploadFileBytes::SIZE_BYTES_MAX_U64,
        });
    }

    ApiError::with_body(UploadFileApiError::InvalidMultipart)
}

async fn read_response(state: AppState, query: PathQuery) -> Response {
    let file_system = state.file_system;
    let admission = state.file_operations.clone();
    let path = query.path.clone();
    match admission
        .run(move || async move { read_file::execute(ReadFile { path }, &file_system) })
        .await
    {
        Ok(Ok(file)) => ([(header::CONTENT_TYPE, file.content_type)], file.bytes).into_response(),
        Ok(Err(error)) => read_file_error(&error).into_response(),
        Err(FileOperationError::Overloaded) => {
            ApiError::with_body(ReadFileApiError::Busy).into_response()
        }
        Err(FileOperationError::Join(error)) => {
            eprintln!("mimux-server: file read worker failed: {error}");
            ApiError::with_body(ReadFileApiError::Unexpected).into_response()
        }
    }
}

fn list_directory_error(error: &list_directory::Error) -> ApiError<ListFilesApiError> {
    match error {
        list_directory::Error::NoHomeDirectory
        | list_directory::Error::Unexpected { .. }
        | list_directory::Error::Database { .. } => {
            ApiError::logged_with_body("file listing failed", error, ListFilesApiError::Unexpected)
        }
        list_directory::Error::PathMustBeAbsolute { path } => {
            ApiError::with_body(ListFilesApiError::PathMustBeAbsolute { path: path.clone() })
        }
        list_directory::Error::NotDirectory { path } => {
            ApiError::with_body(ListFilesApiError::NotDirectory { path: path.clone() })
        }
        list_directory::Error::NotFound { path, .. } => ApiError::logged_with_body(
            "file listing failed",
            error,
            ListFilesApiError::NotFound { path: path.clone() },
        ),
        list_directory::Error::PermissionDenied { path, .. } => ApiError::logged_with_body(
            "file listing failed",
            error,
            ListFilesApiError::AccessDenied { path: path.clone() },
        ),
        list_directory::Error::ProjectSourceUnavailable { .. } => ApiError::logged_with_body(
            "file listing failed",
            error,
            ListFilesApiError::FilterUnavailable,
        ),
    }
}

fn read_file_error(error: &read_file::Error) -> ApiError<ReadFileApiError> {
    match error {
        read_file::Error::MissingPath => ApiError::with_body(ReadFileApiError::MissingPath),
        read_file::Error::PathMustBeAbsolute { path } => {
            ApiError::with_body(ReadFileApiError::PathMustBeAbsolute { path: path.clone() })
        }
        read_file::Error::NotFile { path } => {
            ApiError::with_body(ReadFileApiError::NotFile { path: path.clone() })
        }
        read_file::Error::NotFound { path, .. } => ApiError::logged_with_body(
            "file read failed",
            error,
            ReadFileApiError::NotFound { path: path.clone() },
        ),
        read_file::Error::PermissionDenied { path, .. } => ApiError::logged_with_body(
            "file read failed",
            error,
            ReadFileApiError::AccessDenied { path: path.clone() },
        ),
        read_file::Error::TooLarge { path, size } => {
            ApiError::with_body(ReadFileApiError::TooLarge {
                path: path.clone(),
                size: *size,
            })
        }
        read_file::Error::Unexpected { .. } => {
            ApiError::logged_with_body("file read failed", error, ReadFileApiError::Unexpected)
        }
    }
}

fn upload_file_error(error: &upload_file::Error) -> ApiError<UploadFileApiError> {
    match error {
        upload_file::Error::NotFound { path } => {
            ApiError::with_body(UploadFileApiError::NotFound { path: path.clone() })
        }
        upload_file::Error::NotDirectory { path } => {
            ApiError::with_body(UploadFileApiError::NotDirectory { path: path.clone() })
        }
        upload_file::Error::PermissionDenied { path } => {
            ApiError::with_body(UploadFileApiError::AccessDenied { path: path.clone() })
        }
        upload_file::Error::AlreadyExists { path } => {
            ApiError::with_body(UploadFileApiError::AlreadyExists { path: path.clone() })
        }
        upload_file::Error::Unexpected { .. } => {
            ApiError::logged_with_body("file upload failed", error, UploadFileApiError::Unexpected)
        }
    }
}

fn upload_directory_path_error(error: UploadDirectoryPathError) -> ApiError<UploadFileApiError> {
    ApiError::with_body(UploadFileApiError::PathMustBeAbsolute {
        path: error.into_path().to_string_lossy().into_owned(),
    })
}

fn upload_file_name_error(error: UploadFileNameError) -> ApiError<UploadFileApiError> {
    let body = match error {
        UploadFileNameError::Invalid { file_name } => {
            UploadFileApiError::InvalidFileName { file_name }
        }
        UploadFileNameError::ExtensionNotAllowed { extension } => {
            UploadFileApiError::ExtensionNotAllowed { extension }
        }
    };
    ApiError::with_body(body)
}

fn upload_file_bytes_error(error: UploadFileBytesError) -> ApiError<UploadFileApiError> {
    ApiError::with_body(UploadFileApiError::TooLarge {
        max_size: error.max_size,
    })
}

fn listing_dto(listing: DirectoryListing) -> FileListingDto {
    match listing {
        DirectoryListing::ProfileFilter { roots } => FileListingDto::ProfileFilter {
            roots: roots.into_iter().map(filter_root_dto).collect(),
        },
        DirectoryListing::Directory {
            path,
            parent,
            filter_root,
            entries,
        } => FileListingDto::Directory {
            path: path.to_string_lossy().into_owned(),
            parent: parent.map(|path| path.to_string_lossy().into_owned()),
            filter_root: filter_root.map(filter_root_dto),
            entries: entries.into_iter().map(entry_dto).collect(),
        },
    }
}

fn filter_root_dto(root: ProfileFileFilterRoot) -> ProfileFileFilterRootDto {
    ProfileFileFilterRootDto {
        project_name: root.project_name,
        path: root.path.to_string_lossy().into_owned(),
        project_mux_session_name: root.project_mux_session_name,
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
        let permit = self.try_acquire().ok_or(FileOperationError::Overloaded)?;
        Self::run_permitted(permit, operation).await
    }

    fn try_acquire(&self) -> Option<OwnedSemaphorePermit> {
        self.permits.clone().try_acquire_owned().ok()
    }

    async fn run_permitted<F, Fut, T>(
        permit: OwnedSemaphorePermit,
        operation: F,
    ) -> Result<T, FileOperationError>
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = T> + 'static,
        T: Send + 'static,
    {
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
        assert_eq!(
            serde_json::from_slice::<ListFilesApiError>(&body).unwrap(),
            ListFilesApiError::Unexpected,
        );
        assert!(!String::from_utf8_lossy(&body).contains("database-secret"));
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
        assert_eq!(
            serde_json::from_slice::<ReadFileApiError>(&body).unwrap(),
            ReadFileApiError::Unexpected,
        );
        assert!(!String::from_utf8_lossy(&body).contains("filesystem-secret"));
    }
}
