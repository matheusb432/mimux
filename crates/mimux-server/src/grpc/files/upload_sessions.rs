//! Resumable uploads: translation between the upload session RPCs and their operations.

use std::time::Instant;

use mimux_application::files::{
    append_upload_chunk::{self, AppendUploadChunk, AppendUploadChunkError},
    commit_upload_session::{self, CommitUploadSession, CommitUploadSessionError},
    create_upload_session::{self, CreateUploadSession, CreateUploadSessionError},
    delete_upload_session,
    get_upload_session::{self, GetUploadSession, UploadSessionNotFound},
    upload_sessions::{UploadSessionDestination, UploadSessionOwner, UploadSessionPlan},
};
use mimux_models::{
    ProjectId, UploadDirectoryPath, UploadFileName,
    files::upload_session::{
        UploadChunkBytes, UploadChunkBytesError, UploadFileSize, UploadSessionId,
    },
    host_path,
};
use mimux_wire::pb::{
    AppendUploadChunkRequest, AppendUploadChunkResponse, CommitUploadSessionRequest,
    CommitUploadSessionResponse, CreateUploadSessionRequest, CreateUploadSessionResponse,
    DeleteUploadSessionRequest, DeleteUploadSessionResponse, ErrorDetail, ErrorReason,
    GetUploadSessionRequest, GetUploadSessionResponse, create_upload_session_request,
};
use tonic::{Code, Request, Response, Status};

use super::{
    busy_status, decode_upload_directory, file_name_status, file_operation_status,
    upload_bytes_status, upload_file_status, upload_project_file_status,
};
use crate::{
    connections::ConnectionAccess,
    file_operations::FileOperationAdmission,
    grpc::{error_detail, invalid_argument, logged_status, status},
    state::AppState,
};

pub(super) async fn create(
    state: &AppState,
    request: Request<CreateUploadSessionRequest>,
) -> Result<Response<CreateUploadSessionResponse>, Status> {
    let owner = request
        .extensions()
        .get::<ConnectionAccess>()
        .and_then(|access| access.device.as_ref())
        .map_or(UploadSessionOwner::ThisMachine, |device| {
            UploadSessionOwner::Device(device.id.clone())
        });
    let request = request.into_inner();
    let destination = match request.destination {
        Some(create_upload_session_request::Destination::DirectoryPath(path)) => {
            UploadSessionDestination::Directory(decode_upload_directory(path)?)
        }
        Some(create_upload_session_request::Destination::Project(project)) => {
            UploadSessionDestination::Project {
                project_id: ProjectId::try_new(project.project_id)
                    .map_err(|_| invalid_argument("project_id"))?,
                confirmed_directory: project
                    .directory_path
                    .map(|path| UploadDirectoryPath::try_new(path.into()))
                    .transpose()
                    .map_err(|_| invalid_argument("directory_path"))?,
            }
        }
        None => return Err(invalid_argument("destination")),
    };
    let plan = UploadSessionPlan {
        destination,
        file_name: UploadFileName::try_new(request.file_name).map_err(file_name_status)?,
        size: UploadFileSize::try_new(request.size_bytes).map_err(upload_bytes_status)?,
    };
    let permit = state
        .file_operations
        .try_acquire()
        .ok_or_else(busy_status)?;
    let command = CreateUploadSession {
        owner,
        plan,
        now: Instant::now(),
    };
    let sessions = state.upload_sessions.clone();
    let staging = state.upload_staging.clone();
    let file_system = state.file_system;
    let database = state.db.clone();
    let created = FileOperationAdmission::run_permitted(permit, move || async move {
        create_upload_session::execute(command, &sessions, &staging, &file_system, &database).await
    })
    .await
    .map_err(file_operation_status)?
    .map_err(create_status)?;
    Ok(Response::new(CreateUploadSessionResponse {
        upload_session_id: created.id.to_string(),
        chunk_size_bytes_max: created.chunk_size_bytes_max,
    }))
}

pub(super) async fn append(
    state: &AppState,
    request: Request<AppendUploadChunkRequest>,
) -> Result<Response<AppendUploadChunkResponse>, Status> {
    let request = request.into_inner();
    let command = AppendUploadChunk {
        id: decode_id(request.upload_session_id)?,
        offset_bytes: request.offset_bytes,
        chunk: UploadChunkBytes::try_new(request.data).map_err(|error| match error {
            UploadChunkBytesError::Empty => invalid_argument("data"),
            UploadChunkBytesError::TooLarge { max_size } => status(
                Code::ResourceExhausted,
                "upload chunk is too large",
                ErrorDetail {
                    max_size_bytes: Some(max_size),
                    ..error_detail(ErrorReason::FileTooLarge)
                },
            ),
        })?,
        now: Instant::now(),
    };
    let permit = state
        .file_operations
        .try_acquire()
        .ok_or_else(busy_status)?;
    let sessions = state.upload_sessions.clone();
    let staging = state.upload_staging.clone();
    let staged_size_bytes = FileOperationAdmission::run_permitted(permit, move || {
        std::future::ready(append_upload_chunk::execute(command, &sessions, &staging))
    })
    .await
    .map_err(file_operation_status)?
    .map_err(append_status)?;
    Ok(Response::new(AppendUploadChunkResponse {
        staged_size_bytes,
    }))
}

pub(super) async fn get(
    state: &AppState,
    request: Request<GetUploadSessionRequest>,
) -> Result<Response<GetUploadSessionResponse>, Status> {
    let query = GetUploadSession {
        id: decode_id(request.into_inner().upload_session_id)?,
        now: Instant::now(),
    };
    let sessions = state.upload_sessions.clone();
    let staging = state.upload_staging.clone();
    let progress = tokio::task::spawn_blocking(move || {
        get_upload_session::execute(&query, &sessions, &staging)
    })
    .await
    .map_err(|error| join_status(&error))?
    .map_err(|UploadSessionNotFound| not_found_status())?;
    Ok(Response::new(GetUploadSessionResponse {
        staged_size_bytes: progress.staged_bytes,
        size_bytes: progress.size.bytes(),
    }))
}

pub(super) async fn commit(
    state: &AppState,
    request: Request<CommitUploadSessionRequest>,
) -> Result<Response<CommitUploadSessionResponse>, Status> {
    let command = CommitUploadSession {
        id: decode_id(request.into_inner().upload_session_id)?,
        now: Instant::now(),
    };
    let permit = state
        .file_operations
        .try_acquire()
        .ok_or_else(busy_status)?;
    let sessions = state.upload_sessions.clone();
    let staging = state.upload_staging.clone();
    let file_system = state.file_system;
    let database = state.db.clone();
    let path = FileOperationAdmission::run_permitted(permit, move || async move {
        commit_upload_session::execute(command, &sessions, &staging, &file_system, &database).await
    })
    .await
    .map_err(file_operation_status)?
    .map_err(commit_status)?;
    Ok(Response::new(CommitUploadSessionResponse {
        path: host_path::to_text(&path),
    }))
}

pub(super) async fn delete(
    state: &AppState,
    request: Request<DeleteUploadSessionRequest>,
) -> Result<Response<DeleteUploadSessionResponse>, Status> {
    let id = decode_id(request.into_inner().upload_session_id)?;
    let sessions = state.upload_sessions.clone();
    let staging = state.upload_staging.clone();
    tokio::task::spawn_blocking(move || delete_upload_session::execute(id, &sessions, &staging))
        .await
        .map_err(|error| join_status(&error))?
        .map_err(|UploadSessionNotFound| not_found_status())?;
    Ok(Response::new(DeleteUploadSessionResponse {}))
}

fn decode_id(value: String) -> Result<UploadSessionId, Status> {
    UploadSessionId::try_new(value).map_err(|_| invalid_argument("upload_session_id"))
}

fn not_found_status() -> Status {
    status(
        Code::NotFound,
        "upload session was not found",
        error_detail(ErrorReason::UploadSessionNotFound),
    )
}

fn join_status(error: &tokio::task::JoinError) -> Status {
    logged_status(
        "upload session worker failed",
        &error,
        Code::Internal,
        "upload session operation failed",
        error_detail(ErrorReason::Unexpected),
    )
}

fn staging_status(error: &mimux_application::ports::UploadStagingError) -> Status {
    logged_status(
        "upload staging failed",
        error,
        Code::Internal,
        "upload staging failed",
        error_detail(ErrorReason::Unexpected),
    )
}

fn create_status(error: CreateUploadSessionError) -> Status {
    match error {
        CreateUploadSessionError::Upload(error) => upload_file_status(error),
        CreateUploadSessionError::Project(error) => upload_project_file_status(error),
        CreateUploadSessionError::Exhausted => status(
            Code::ResourceExhausted,
            "too many uploads are in progress",
            error_detail(ErrorReason::UploadSessionsExhausted),
        ),
        CreateUploadSessionError::Staging(error) => staging_status(&error),
    }
}

fn append_status(error: AppendUploadChunkError) -> Status {
    match error {
        AppendUploadChunkError::NotFound => not_found_status(),
        AppendUploadChunkError::Busy => busy_status(),
        AppendUploadChunkError::BeyondSize { size_bytes } => status(
            Code::OutOfRange,
            "upload chunk ends past the declared size",
            ErrorDetail {
                size_bytes: Some(size_bytes),
                ..error_detail(ErrorReason::InvalidArgument)
            },
        ),
        AppendUploadChunkError::Staging(error) => staging_status(&error),
    }
}

fn commit_status(error: CommitUploadSessionError) -> Status {
    match error {
        CommitUploadSessionError::NotFound => not_found_status(),
        CommitUploadSessionError::Busy => busy_status(),
        CommitUploadSessionError::Incomplete { staged_bytes, .. } => status(
            Code::FailedPrecondition,
            "upload session is missing bytes",
            ErrorDetail {
                size_bytes: Some(staged_bytes),
                ..error_detail(ErrorReason::UploadSessionIncomplete)
            },
        ),
        CommitUploadSessionError::Upload(error) => upload_file_status(error),
        CommitUploadSessionError::Project(error) => upload_project_file_status(error),
    }
}
