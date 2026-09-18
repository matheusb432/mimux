use mimux_application::files::{
    self,
    get_profile_file_scope::{
        self, GetProfileFileScope, GetProfileFileScopeError, ProfileFileRoot, ProfileFileScope,
    },
    get_upload_file_constraints::{self, GetUploadFileConstraints},
    list_directory::{
        self, AbsoluteDirectoryPath, DirectoryEntry, DirectoryListing, DirectoryPage,
        DirectoryTarget, ListDirectory, ListDirectoryError,
    },
    read_file::{self, ReadFile},
    search_files::{self, SearchFiles, SearchFilesError, SearchFilesScope},
    upload_file::{self, UploadFile},
    upload_project_file::{self, UploadProjectFile, UploadProjectFileError},
};
use mimux_models::{
    FileSearchQuery, ProjectId, UploadDirectoryPath, UploadFileBytes, UploadFileName,
    UploadFileNameError,
};
use mimux_wire::pb::{
    self, AllFilesScope, ErrorDetail, ErrorReason, FileEntry, FileEntryKind,
    GetProfileFileScopeRequest, GetProfileFileScopeResponse, GetUploadFileConstraintsRequest,
    GetUploadFileConstraintsResponse, ListDirectoryRequest, ListDirectoryResponse,
    ProjectDirectoryScope, ReadFileRequest, ReadFileResponse, SearchFilesIncompleteReason,
    SearchFilesRequest, SearchFilesResponse, UploadFileRequest, UploadFileResponse,
    UploadProjectFileRequest, UploadProjectFileResponse, file_service_server::FileService,
    list_directory_request, profile_file_scope, search_files_request,
};
use tonic::{Code, Request, Response, Status};

use crate::{
    file_operations::{FileOperationAdmission, FileOperationError},
    grpc::{
        acquire_database_connection, decode_profile_id, error_detail, invalid_argument,
        logged_status, profile_not_found, status,
    },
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
    async fn get_profile_file_scope(
        &self,
        request: Request<GetProfileFileScopeRequest>,
    ) -> Result<Response<GetProfileFileScopeResponse>, Status> {
        let profile_id = decode_profile_id(request.into_inner().profile_id)?;
        let permit = self
            .state
            .file_operations
            .try_acquire()
            .ok_or_else(busy_status)?;
        let file_system = self.state.file_system;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let scope = FileOperationAdmission::run_permitted(permit, move || async move {
            get_profile_file_scope::execute(
                GetProfileFileScope { profile_id },
                &mut connection,
                &file_system,
            )
            .await
        })
        .await
        .map_err(file_operation_status)?
        .map_err(get_profile_file_scope_status)?;
        Ok(Response::new(GetProfileFileScopeResponse {
            scope: Some(encode_profile_file_scope(scope)),
        }))
    }

    async fn list_directory(
        &self,
        request: Request<ListDirectoryRequest>,
    ) -> Result<Response<ListDirectoryResponse>, Status> {
        let request = request.into_inner();
        let page = DirectoryPage::try_new(request.page_size, request.page_token.as_deref())
            .map_err(|_| invalid_argument("page"))?;
        let target = match request.target {
            Some(list_directory_request::Target::Home(_)) => DirectoryTarget::Home,
            Some(list_directory_request::Target::AbsolutePath(path)) => {
                DirectoryTarget::AbsolutePath(AbsoluteDirectoryPath::try_new(path).map_err(
                    |error| {
                        status(
                            Code::InvalidArgument,
                            "file path must be absolute",
                            ErrorDetail {
                                path: Some(error.path),
                                ..error_detail(ErrorReason::PathMustBeAbsolute)
                            },
                        )
                    },
                )?)
            }
            Some(list_directory_request::Target::Project(project)) => DirectoryTarget::Project {
                project_id: ProjectId::try_new(project.project_id)
                    .map_err(|_| invalid_argument("project_id"))?,
                path: AbsoluteDirectoryPath::try_new(project.path).map_err(|error| {
                    status(
                        Code::InvalidArgument,
                        "file path must be absolute",
                        ErrorDetail {
                            path: Some(error.path),
                            ..error_detail(ErrorReason::PathMustBeAbsolute)
                        },
                    )
                })?,
            },
            Some(list_directory_request::Target::ProjectUploads(project)) => {
                DirectoryTarget::ProjectUploads {
                    project_id: ProjectId::try_new(project.project_id)
                        .map_err(|_| invalid_argument("project_id"))?,
                    path: decode_absolute_directory_path(project.path)?,
                }
            }
            None => return Err(invalid_argument("target")),
        };
        let file_system = self.state.file_system;
        let project_file_visibility = self.state.project_file_visibility.clone();
        let database = self.state.db.clone();
        let directory = self
            .state
            .file_operations
            .run(move || async move {
                list_directory::execute(
                    ListDirectory {
                        target,
                        page,
                        show_hidden_files: request.show_hidden_files,
                    },
                    &file_system,
                    &project_file_visibility,
                    &database,
                )
                .await
            })
            .await
            .map_err(file_operation_status)?
            .map_err(list_directory_status)?;
        Ok(Response::new(ListDirectoryResponse {
            directory: Some(encode_directory_listing(directory)),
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

    async fn search_files(
        &self,
        request: Request<SearchFilesRequest>,
    ) -> Result<Response<SearchFilesResponse>, Status> {
        let request = request.into_inner();
        let query =
            FileSearchQuery::try_new(request.query).map_err(|_| invalid_argument("query"))?;
        let scope = match request.target {
            Some(search_files_request::Target::Home(_)) => SearchFilesScope::Home,
            Some(search_files_request::Target::AbsolutePath(path)) => {
                SearchFilesScope::AbsolutePath(decode_absolute_directory_path(path)?)
            }
            Some(search_files_request::Target::Project(project)) => SearchFilesScope::Project {
                project_id: ProjectId::try_new(project.project_id)
                    .map_err(|_| invalid_argument("project_id"))?,
                path: decode_absolute_directory_path(project.path)?,
            },
            Some(search_files_request::Target::ProfileId(profile_id)) => {
                SearchFilesScope::Profile(decode_profile_id(profile_id)?)
            }
            None => return Err(invalid_argument("target")),
        };
        let file_system = self.state.file_system;
        let project_file_visibility = self.state.project_file_visibility.clone();
        let database = self.state.database.clone();
        let result = self
            .state
            .file_operations
            .run(move || async move {
                search_files::execute(
                    SearchFiles {
                        scope,
                        query,
                        show_hidden_files: request.show_hidden_files,
                        depth: if request.folder_only {
                            search_files::SearchFilesDepth::Folder
                        } else {
                            search_files::SearchFilesDepth::Recursive
                        },
                    },
                    &file_system,
                    &project_file_visibility,
                    &database,
                )
                .await
            })
            .await
            .map_err(file_operation_status)?
            .map_err(search_files_status)?;
        Ok(Response::new(SearchFilesResponse {
            entries: result
                .entries
                .into_iter()
                .map(encode_search_file_entry)
                .collect(),
            incomplete_reasons: result
                .incomplete_reasons
                .into_iter()
                .map(encode_search_incomplete_reason)
                .collect(),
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

    async fn upload_project_file(
        &self,
        request: Request<UploadProjectFileRequest>,
    ) -> Result<Response<UploadProjectFileResponse>, Status> {
        let permit = self
            .state
            .file_operations
            .try_acquire()
            .ok_or_else(busy_status)?;
        let request = request.into_inner();
        let command = UploadProjectFile {
            project_id: ProjectId::try_new(request.project_id)
                .map_err(|_| invalid_argument("project_id"))?,
            directory: UploadDirectoryPath::try_new(request.directory_path)
                .map_err(|_| invalid_argument("directory_path"))?,
            file_name: UploadFileName::try_new(request.file_name).map_err(file_name_status)?,
            file_bytes: UploadFileBytes::try_new(request.data).map_err(upload_bytes_status)?,
        };
        let database = self.state.db.clone();
        let file_system = self.state.file_system;
        let path = FileOperationAdmission::run_permitted(permit, move || async move {
            upload_project_file::execute(command, &database, &file_system).await
        })
        .await
        .map_err(file_operation_status)?
        .map_err(upload_project_file_status)?;
        Ok(Response::new(UploadProjectFileResponse {
            path: path.to_string_lossy().into_owned(),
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

fn decode_absolute_directory_path(path: String) -> Result<AbsoluteDirectoryPath, Status> {
    AbsoluteDirectoryPath::try_new(path).map_err(|error| {
        status(
            Code::InvalidArgument,
            "file path must be absolute",
            ErrorDetail {
                path: Some(error.path),
                ..error_detail(ErrorReason::PathMustBeAbsolute)
            },
        )
    })
}

fn encode_profile_file_scope(scope: ProfileFileScope) -> pb::ProfileFileScope {
    let value = match scope {
        ProfileFileScope::AllFiles => profile_file_scope::Value::AllFiles(AllFilesScope {}),
        ProfileFileScope::ProjectDirectories { roots } => {
            profile_file_scope::Value::ProjectDirectories(ProjectDirectoryScope {
                roots: roots.into_iter().map(encode_profile_file_root).collect(),
            })
        }
    };
    pb::ProfileFileScope { value: Some(value) }
}

fn encode_profile_file_root(root: ProfileFileRoot) -> pb::ProfileFileRoot {
    let ProfileFileRoot { project_id, path } = root;
    pb::ProfileFileRoot {
        project_id: project_id.to_string(),
        path: path.to_string_lossy().into_owned(),
    }
}

fn encode_directory_listing(listing: DirectoryListing) -> pb::DirectoryListing {
    pb::DirectoryListing {
        path: listing.path.to_string_lossy().into_owned(),
        parent: listing
            .parent
            .map(|path| path.to_string_lossy().into_owned()),
        entries: listing.entries.into_iter().map(encode_entry).collect(),
        next_page_token: listing.next_page_token,
    }
}

fn encode_entry(entry: DirectoryEntry) -> FileEntry {
    FileEntry {
        name: entry.name,
        kind: encode_entry_kind(entry.kind),
        size_bytes: entry.size,
        modified_unix_seconds: entry.modified,
    }
}

fn encode_search_file_entry(entry: search_files::SearchFileEntry) -> pb::SearchFileEntry {
    pb::SearchFileEntry {
        path: entry.path.to_string_lossy().into_owned(),
        root_path: entry.root_path.to_string_lossy().into_owned(),
        relative_path: entry.relative_path,
        project_id: entry.project_id.map(ProjectId::into_inner),
        name: entry.name,
        kind: encode_entry_kind(entry.kind),
    }
}

fn encode_entry_kind(kind: files::FileEntryKind) -> i32 {
    i32::from(match kind {
        files::FileEntryKind::Directory => FileEntryKind::Directory,
        files::FileEntryKind::File => FileEntryKind::File,
        files::FileEntryKind::SymlinkDirectory => FileEntryKind::SymlinkDirectory,
        files::FileEntryKind::SymlinkFile => FileEntryKind::SymlinkFile,
        files::FileEntryKind::Other => FileEntryKind::Other,
    })
}

const fn encode_search_incomplete_reason(reason: search_files::SearchFilesIncompleteReason) -> i32 {
    match reason {
        search_files::SearchFilesIncompleteReason::DepthLimit => {
            SearchFilesIncompleteReason::DepthLimit as i32
        }
        search_files::SearchFilesIncompleteReason::EntryLimit => {
            SearchFilesIncompleteReason::EntryLimit as i32
        }
        search_files::SearchFilesIncompleteReason::ResultLimit => {
            SearchFilesIncompleteReason::ResultLimit as i32
        }
        search_files::SearchFilesIncompleteReason::TimeLimit => {
            SearchFilesIncompleteReason::TimeLimit as i32
        }
        search_files::SearchFilesIncompleteReason::LocationUnavailable => {
            SearchFilesIncompleteReason::LocationUnavailable as i32
        }
    }
}

fn list_directory_status(error: ListDirectoryError) -> Status {
    match error {
        ListDirectoryError::InvalidPageToken => invalid_argument("page_token"),
        ListDirectoryError::OutsideUploadDirectory { .. } => invalid_argument("path"),
        ListDirectoryError::EntryLimit { path } => status(
            Code::ResourceExhausted,
            "directory exceeds the listing entry limit",
            ErrorDetail {
                path: Some(path),
                ..error_detail(ErrorReason::DirectoryEntryLimit)
            },
        ),
        ListDirectoryError::NotDirectory { path } => status(
            Code::FailedPrecondition,
            "file path is not a directory",
            ErrorDetail {
                path: Some(path),
                ..error_detail(ErrorReason::NotDirectory)
            },
        ),
        ListDirectoryError::NotFound { path, message } => logged_status(
            "file listing failed",
            &message,
            Code::NotFound,
            "file path was not found",
            ErrorDetail {
                path: Some(path),
                ..error_detail(ErrorReason::NotFound)
            },
        ),
        ListDirectoryError::PermissionDenied { path, message } => logged_status(
            "file listing failed",
            &message,
            Code::PermissionDenied,
            "file path access was denied",
            ErrorDetail {
                path: Some(path),
                ..error_detail(ErrorReason::AccessDenied)
            },
        ),
        ListDirectoryError::ProjectNotFound { project_id } => status(
            Code::NotFound,
            "project was not found",
            ErrorDetail {
                project_id: Some(project_id.into_inner()),
                ..error_detail(ErrorReason::ProjectNotFound)
            },
        ),
        error @ (ListDirectoryError::NoHomeDirectory | ListDirectoryError::Unexpected { .. }) => {
            logged_status(
                "file listing failed",
                &error,
                Code::Internal,
                "file listing failed",
                error_detail(ErrorReason::Unexpected),
            )
        }
    }
}

fn search_files_status(error: SearchFilesError) -> Status {
    match error {
        SearchFilesError::NotDirectory { path } => status(
            Code::FailedPrecondition,
            "file-search path is not a directory",
            ErrorDetail {
                path: Some(path),
                ..error_detail(ErrorReason::NotDirectory)
            },
        ),
        SearchFilesError::NotFound { path, message } => logged_status(
            "file search failed",
            &message,
            Code::NotFound,
            "file-search path was not found",
            ErrorDetail {
                path: Some(path),
                ..error_detail(ErrorReason::NotFound)
            },
        ),
        SearchFilesError::PermissionDenied { path, message } => logged_status(
            "file search failed",
            &message,
            Code::PermissionDenied,
            "file-search path access was denied",
            ErrorDetail {
                path: Some(path),
                ..error_detail(ErrorReason::AccessDenied)
            },
        ),
        SearchFilesError::ProjectNotFound { project_id } => status(
            Code::NotFound,
            "project was not found",
            ErrorDetail {
                project_id: Some(project_id.into_inner()),
                ..error_detail(ErrorReason::ProjectNotFound)
            },
        ),
        SearchFilesError::ProfileNotFound { profile_id } => profile_not_found(profile_id),
        SearchFilesError::OutsideProjectRoot { path, .. } => status(
            Code::InvalidArgument,
            "file-search path is outside the project root",
            ErrorDetail {
                path: Some(path),
                ..error_detail(ErrorReason::InvalidArgument)
            },
        ),
        error @ (SearchFilesError::NoHomeDirectory | SearchFilesError::Unexpected { .. }) => {
            logged_status(
                "file search failed",
                &error,
                Code::Internal,
                "file search failed",
                error_detail(ErrorReason::Unexpected),
            )
        }
    }
}

fn get_profile_file_scope_status(error: GetProfileFileScopeError) -> Status {
    match error {
        GetProfileFileScopeError::ProfileNotFound(profile_id) => profile_not_found(profile_id),
        GetProfileFileScopeError::Unexpected(error) => logged_status(
            "profile file scope failed",
            &error,
            Code::Internal,
            "profile file scope failed",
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

fn upload_bytes_status(error: mimux_models::UploadFileBytesError) -> Status {
    status(
        Code::ResourceExhausted,
        "uploaded file is too large",
        ErrorDetail {
            max_size_bytes: Some(error.max_size),
            ..error_detail(ErrorReason::FileTooLarge)
        },
    )
}

fn upload_project_file_status(error: UploadProjectFileError) -> Status {
    match error {
        UploadProjectFileError::Upload(error) => upload_file_status(error),
        UploadProjectFileError::Project(
            mimux_application::projects::get_project::GetProjectError::NotFound { project_id },
        ) => status(
            Code::NotFound,
            "project was not found",
            ErrorDetail {
                project_id: Some(project_id.into_inner()),
                ..error_detail(ErrorReason::ProjectNotFound)
            },
        ),
        UploadProjectFileError::ProjectDisabled => status(
            Code::FailedPrecondition,
            "project is disabled",
            error_detail(ErrorReason::ProjectAlreadyDisabled),
        ),
        UploadProjectFileError::DestinationChanged => status(
            Code::FailedPrecondition,
            "upload destination changed",
            error_detail(ErrorReason::UploadDestinationChanged),
        ),
        error => logged_status(
            "project upload failed",
            &error,
            Code::Internal,
            "project upload failed",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}
