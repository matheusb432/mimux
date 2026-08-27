use mimux_application::files::{
    get_upload_file_constraints::{self, GetUploadFileConstraints},
    list_directory::{
        self, DirectoryEntry, DirectoryEntryKind, DirectoryListing, ListDirectory,
        ProfileFileFilterRoot,
    },
    read_file::{self, ReadFile},
    upload_file::{self, UploadFile},
};
use mimux_models::{UploadDirectoryPath, UploadFileBytes, UploadFileName, UploadFileNameError};
use mimux_wire::v1::{
    self, ErrorDetail, ErrorReason, FileEntry, FileEntryKind, FileListing, GetFileListingRequest,
    GetFileListingResponse, GetUploadFileConstraintsRequest, GetUploadFileConstraintsResponse,
    ProfileFileFilterListing, ReadFileRequest, ReadFileResponse, UploadFileRequest,
    UploadFileResponse, file_listing, file_service_server::FileService,
};
use tonic::{Code, Request, Response, Status};

use crate::{
    file_operations::{FileOperationAdmission, FileOperationError},
    grpc::{error_detail, logged_status, status},
    state::AppState,
};

#[derive(Clone)]
pub(super) struct FileApi {
    state: AppState,
}

impl FileApi {
    pub(super) const fn new(state: AppState) -> Self {
        Self { state }
    }
}

#[tonic::async_trait]
impl FileService for FileApi {
    async fn get_file_listing(
        &self,
        request: Request<GetFileListingRequest>,
    ) -> Result<Response<GetFileListingResponse>, Status> {
        let file_system = self.state.file_system;
        let database = self.state.database.clone();
        let admission = self.state.file_operations.clone();
        let path = request.into_inner().path;
        let listing = admission
            .run(move || async move {
                list_directory::execute(ListDirectory { path }, &database, &file_system).await
            })
            .await
            .map_err(file_operation_status)?
            .map_err(list_directory_status)?;
        Ok(Response::new(GetFileListingResponse {
            listing: Some(encode_listing(listing)),
        }))
    }

    async fn read_file(
        &self,
        request: Request<ReadFileRequest>,
    ) -> Result<Response<ReadFileResponse>, Status> {
        let file_system = self.state.file_system;
        let admission = self.state.file_operations.clone();
        let path = request.into_inner().path;
        let file =
            admission
                .run(move || async move {
                    read_file::execute(ReadFile { path: Some(path) }, &file_system)
                })
                .await
                .map_err(file_operation_status)?
                .map_err(read_file_status)?;
        Ok(Response::new(ReadFileResponse {
            content_type: file.content_type,
            data: file.bytes,
        }))
    }

    async fn get_upload_file_constraints(
        &self,
        _: Request<GetUploadFileConstraintsRequest>,
    ) -> Result<Response<GetUploadFileConstraintsResponse>, Status> {
        let constraints = get_upload_file_constraints::execute(GetUploadFileConstraints);
        Ok(Response::new(GetUploadFileConstraintsResponse {
            extensions_allowed: constraints
                .extensions_allowed
                .iter()
                .map(|extension| (*extension).to_owned())
                .collect(),
            size_bytes_max: constraints.size_bytes_max,
        }))
    }

    async fn upload_file(
        &self,
        request: Request<UploadFileRequest>,
    ) -> Result<Response<UploadFileResponse>, Status> {
        let admission = self.state.file_operations.clone();
        let permit = admission.try_acquire().ok_or_else(busy_status)?;
        let request = request.into_inner();
        let directory = UploadDirectoryPath::try_new(request.directory_path).map_err(|error| {
            let path = error.into_path().to_string_lossy().into_owned();
            status(
                Code::InvalidArgument,
                "upload destination path must be absolute",
                ErrorDetail {
                    path: Some(path),
                    ..error_detail(ErrorReason::PathMustBeAbsolute)
                },
            )
        })?;
        let file_name = UploadFileName::try_new(request.file_name).map_err(file_name_status)?;
        let file_bytes = UploadFileBytes::try_new(request.data).map_err(|error| {
            status(
                Code::ResourceExhausted,
                "uploaded file is too large",
                ErrorDetail {
                    max_size_bytes: Some(error.max_size),
                    ..error_detail(ErrorReason::FileTooLarge)
                },
            )
        })?;
        let command = UploadFile::new(directory, file_name, file_bytes);
        let file_system = self.state.file_system;
        let uploaded = FileOperationAdmission::run_permitted(permit, move || async move {
            upload_file::execute(command, &file_system)
        })
        .await
        .map_err(file_operation_status)?
        .map_err(upload_file_status)?;
        Ok(Response::new(UploadFileResponse {
            path: uploaded.path.to_string_lossy().into_owned(),
            size_bytes: uploaded.size,
        }))
    }
}

fn encode_listing(listing: DirectoryListing) -> FileListing {
    let value = match listing {
        DirectoryListing::ProfileFilter { roots } => {
            file_listing::Value::ProfileFilter(ProfileFileFilterListing {
                roots: roots.into_iter().map(encode_filter_root).collect(),
            })
        }
        DirectoryListing::Directory {
            path,
            parent,
            filter_root,
            entries,
        } => file_listing::Value::Directory(v1::DirectoryListing {
            path: path.to_string_lossy().into_owned(),
            parent: parent.map(|path| path.to_string_lossy().into_owned()),
            filter_root: filter_root.map(encode_filter_root),
            entries: entries.into_iter().map(encode_entry).collect(),
        }),
    };
    FileListing { value: Some(value) }
}

fn encode_filter_root(root: ProfileFileFilterRoot) -> v1::ProfileFileFilterRoot {
    let ProfileFileFilterRoot {
        project_name,
        path,
        project_mux_session_name,
    } = root;
    v1::ProfileFileFilterRoot {
        project_name: project_name.to_string(),
        path: path.to_string_lossy().into_owned(),
        project_mux_session_name: project_mux_session_name.to_string(),
    }
}

fn encode_entry(entry: DirectoryEntry) -> FileEntry {
    FileEntry {
        name: entry.name,
        kind: i32::from(match entry.kind {
            DirectoryEntryKind::Directory => FileEntryKind::Directory,
            DirectoryEntryKind::File => FileEntryKind::File,
            DirectoryEntryKind::SymlinkDirectory => FileEntryKind::SymlinkDirectory,
            DirectoryEntryKind::SymlinkFile => FileEntryKind::SymlinkFile,
            DirectoryEntryKind::Other => FileEntryKind::Other,
        }),
        size_bytes: entry.size,
        modified_unix_seconds: entry.modified,
    }
}

fn list_directory_status(error: list_directory::Error) -> Status {
    match error {
        list_directory::Error::PathMustBeAbsolute { path } => status(
            Code::InvalidArgument,
            "file path must be absolute",
            ErrorDetail {
                path: Some(path),
                ..error_detail(ErrorReason::PathMustBeAbsolute)
            },
        ),
        list_directory::Error::NotDirectory { path } => status(
            Code::FailedPrecondition,
            "file path is not a directory",
            ErrorDetail {
                path: Some(path),
                ..error_detail(ErrorReason::NotDirectory)
            },
        ),
        list_directory::Error::NotFound { path, message } => logged_status(
            "file listing failed",
            &message,
            Code::NotFound,
            "file path was not found",
            ErrorDetail {
                path: Some(path),
                ..error_detail(ErrorReason::NotFound)
            },
        ),
        list_directory::Error::PermissionDenied { path, message } => logged_status(
            "file listing failed",
            &message,
            Code::PermissionDenied,
            "file path access was denied",
            ErrorDetail {
                path: Some(path),
                ..error_detail(ErrorReason::AccessDenied)
            },
        ),
        error @ (list_directory::Error::NoHomeDirectory
        | list_directory::Error::Unexpected { .. }
        | list_directory::Error::Database { .. }) => logged_status(
            "file listing failed",
            &error,
            Code::Internal,
            "file listing failed",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn read_file_status(error: read_file::Error) -> Status {
    match error {
        read_file::Error::MissingPath => status(
            Code::InvalidArgument,
            "file path is required",
            error_detail(ErrorReason::InvalidArgument),
        ),
        read_file::Error::PathMustBeAbsolute { path } => status(
            Code::InvalidArgument,
            "file path must be absolute",
            ErrorDetail {
                path: Some(path),
                ..error_detail(ErrorReason::PathMustBeAbsolute)
            },
        ),
        read_file::Error::NotFile { path } => status(
            Code::FailedPrecondition,
            "file path is not a file",
            ErrorDetail {
                path: Some(path),
                ..error_detail(ErrorReason::NotFile)
            },
        ),
        read_file::Error::NotFound { path, message } => logged_status(
            "file read failed",
            &message,
            Code::NotFound,
            "file path was not found",
            ErrorDetail {
                path: Some(path),
                ..error_detail(ErrorReason::NotFound)
            },
        ),
        read_file::Error::PermissionDenied { path, message } => logged_status(
            "file read failed",
            &message,
            Code::PermissionDenied,
            "file path access was denied",
            ErrorDetail {
                path: Some(path),
                ..error_detail(ErrorReason::AccessDenied)
            },
        ),
        read_file::Error::TooLarge { path, size } => status(
            Code::ResourceExhausted,
            "file is too large",
            ErrorDetail {
                path: Some(path),
                size_bytes: Some(size),
                ..error_detail(ErrorReason::FileTooLarge)
            },
        ),
        error @ read_file::Error::Unexpected { .. } => logged_status(
            "file read failed",
            &error,
            Code::Internal,
            "file read failed",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn upload_file_status(error: upload_file::Error) -> Status {
    match error {
        upload_file::Error::NotFound { path } => status(
            Code::NotFound,
            "upload destination was not found",
            ErrorDetail {
                path: Some(path),
                ..error_detail(ErrorReason::NotFound)
            },
        ),
        upload_file::Error::NotDirectory { path } => status(
            Code::FailedPrecondition,
            "upload destination is not a directory",
            ErrorDetail {
                path: Some(path),
                ..error_detail(ErrorReason::NotDirectory)
            },
        ),
        upload_file::Error::PermissionDenied { path } => status(
            Code::PermissionDenied,
            "upload destination access was denied",
            ErrorDetail {
                path: Some(path),
                ..error_detail(ErrorReason::AccessDenied)
            },
        ),
        upload_file::Error::AlreadyExists { path } => status(
            Code::AlreadyExists,
            "uploaded file already exists",
            ErrorDetail {
                path: Some(path),
                ..error_detail(ErrorReason::AlreadyExists)
            },
        ),
        error @ upload_file::Error::Unexpected { .. } => logged_status(
            "file upload failed",
            &error,
            Code::Internal,
            "file upload failed",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn file_name_status(error: UploadFileNameError) -> Status {
    match error {
        UploadFileNameError::Invalid { file_name } => status(
            Code::InvalidArgument,
            "upload filename is invalid",
            ErrorDetail {
                file_name: Some(file_name),
                ..error_detail(ErrorReason::InvalidFileName)
            },
        ),
        UploadFileNameError::ExtensionNotAllowed { extension } => status(
            Code::InvalidArgument,
            "upload filename extension is not allowed",
            ErrorDetail {
                extension,
                ..error_detail(ErrorReason::ExtensionNotAllowed)
            },
        ),
    }
}

fn file_operation_status(error: FileOperationError) -> Status {
    match error {
        FileOperationError::Overloaded => busy_status(),
        FileOperationError::Join(error) => logged_status(
            "file operation worker failed",
            &error,
            Code::Internal,
            "file operation failed",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn busy_status() -> Status {
    status(
        Code::ResourceExhausted,
        "file operations are busy",
        error_detail(ErrorReason::Busy),
    )
}
