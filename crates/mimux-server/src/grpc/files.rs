mod upload_sessions;

use std::{num::NonZeroU32, time::Instant};

use mimux_application::{
    files::{
        self,
        get_profile_file_scope::{
            self, GetProfileFileScope, GetProfileFileScopeError, ProfileFileRoot, ProfileFileScope,
        },
        get_upload_file_constraints::{self, GetUploadFileConstraints},
        list_directory::{
            self, AbsoluteDirectoryPath, DirectoryEntry, DirectoryListing, DirectoryPage,
            DirectoryTarget, ListDirectory, ListDirectoryError,
        },
        read_file::{self, FilePreviewBounds, FileRead, FileReadContent, ReadFile},
        search_files::{self, SearchFiles, SearchFilesError, SearchFilesScope},
        upload_file::{self, UploadFile},
        upload_project_file::{self, UploadProjectFile, UploadProjectFileError},
        upload_remote_project_file::{self, UploadRemoteProjectFile, UploadRemoteProjectFileError},
    },
    ports::RemoteProjectUploadError,
};
use mimux_ast_parser::{SyntaxToken, SyntaxTokenClass};
use mimux_models::{
    FileSearchQuery, ProjectId, RemoteHost, RemoteHostSignOfLife, SessionName, UploadDirectoryPath,
    UploadFileBytes, UploadFileName, UploadFileNameError, files::FileVersion, host_path,
};
use mimux_wire::{
    host_forward::HostForwardMethod,
    pb::{
        self, AllFilesScope, AppendUploadChunkRequest, AppendUploadChunkResponse,
        CommitUploadSessionRequest, CommitUploadSessionResponse, CreateUploadSessionRequest,
        CreateUploadSessionResponse, DeleteUploadSessionRequest, DeleteUploadSessionResponse,
        ErrorDetail, ErrorReason, FileEntry, FileEntryKind, GetProfileFileScopeRequest,
        GetProfileFileScopeResponse, GetUploadFileConstraintsRequest,
        GetUploadFileConstraintsResponse, GetUploadSessionRequest, GetUploadSessionResponse,
        ListDirectoryRequest, ListDirectoryResponse, ProjectDirectoryScope, ReadFileDataKind,
        ReadFileRequest, ReadFileResponse, SearchFilesIncompleteReason, SearchFilesRequest,
        SearchFilesResponse, UploadFileRequest, UploadFileResponse, UploadProjectFileRequest,
        UploadProjectFileResponse, file_service_server::FileService, list_directory_request,
        profile_file_scope, search_files_request,
    },
};
use tonic::{Code, Request, Response, Status};

use crate::{
    file_operations::{FileOperationAdmission, FileOperationError},
    grpc::{
        acquire_database_connection, decode_profile_id, error_detail, host_forward,
        invalid_argument, logged_status, profile_not_found, status, unavailable_hosts,
    },
    remote_hosts::RemoteHosts,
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
        let mut request = request.into_inner();
        if let Some(list_directory_request::Target::TerminalSession(directory)) =
            &mut request.target
            && let Some(host) = directory.host.take()
        {
            let host = RemoteHost::try_new(host).map_err(|_| invalid_argument("host"))?;
            return host_forward::forward(
                &self.state,
                &host,
                HostForwardMethod::ListDirectory,
                &request,
            )
            .await
            .map(Response::new);
        }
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
            Some(list_directory_request::Target::TerminalSession(directory)) => {
                DirectoryTarget::TerminalSession {
                    session_name: SessionName::try_new(directory.session_name)
                        .map_err(|_| invalid_argument("session_name"))?,
                    path: decode_absolute_directory_path(directory.path)?,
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
        let mut request = request.into_inner();
        if let Some(host) = request.host.take() {
            let host = RemoteHost::try_new(host).map_err(|_| invalid_argument("host"))?;
            return host_forward::forward(
                &self.state,
                &host,
                HostForwardMethod::ReadFile,
                &request,
            )
            .await
            .map(Response::new);
        }
        let file_system = self.state.file_system;
        let admission = self.state.file_operations.clone();
        let query = decode_read_file(request)?;
        let read = admission
            .run(move || async move { read_file::execute(query, &file_system) })
            .await
            .map_err(file_operation_status)?
            .map_err(read_file_status)?;
        Ok(Response::new(encode_read_file(read)))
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
        let (roots, entries) = encode_search_file_entries(result.entries);
        Ok(Response::new(SearchFilesResponse {
            entries,
            roots,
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
        let project_id =
            ProjectId::try_new(request.project_id).map_err(|_| invalid_argument("project_id"))?;
        let confirmed_directory = request
            .directory_path
            .map(|path| UploadDirectoryPath::try_new(path.into()))
            .transpose()
            .map_err(|_| invalid_argument("directory_path"))?;
        let file_name = UploadFileName::try_new(request.file_name).map_err(file_name_status)?;
        let file_bytes = UploadFileBytes::try_new(request.data).map_err(upload_bytes_status)?;
        if let Some(host) = request.host {
            let host = RemoteHost::try_new(host).map_err(|_| invalid_argument("host"))?;
            // Only this machine's destinations are shown for confirmation.
            if confirmed_directory.is_some() {
                return Err(invalid_argument("directory_path"));
            }
            let _permit = permit;
            let remote_hosts = &self.state.remote_hosts;
            let contact_started_at = Instant::now();
            let uploaded = upload_remote_project_file::execute(
                UploadRemoteProjectFile {
                    host: host.clone(),
                    project_id,
                    file_name,
                    file_bytes,
                },
                &remote_hosts.snapshot(),
                &remote_hosts.client,
            )
            .await;
            let path = match uploaded {
                Ok(path) => path,
                Err(error) => {
                    return Err(upload_remote_project_file_status(
                        remote_hosts,
                        &host,
                        contact_started_at,
                        error,
                    )
                    .await);
                }
            };
            remote_hosts
                .observe_sign_of_life(&host, RemoteHostSignOfLife::RemoteOperationSucceeded);
            return Ok(Response::new(UploadProjectFileResponse {
                path: path.into_inner(),
            }));
        }
        let command = UploadProjectFile {
            project_id,
            confirmed_directory,
            file_name,
            file_bytes,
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
            path: host_path::to_text(&path),
        }))
    }

    async fn upload_file(
        &self,
        request: Request<UploadFileRequest>,
    ) -> Result<Response<UploadFileResponse>, Status> {
        let admission = self.state.file_operations.clone();
        let permit = admission.try_acquire().ok_or_else(busy_status)?;
        let request = request.into_inner();
        let directory = decode_upload_directory(request.directory_path)?;
        let file_name = UploadFileName::try_new(request.file_name).map_err(file_name_status)?;
        let file_bytes = UploadFileBytes::try_new(request.data).map_err(upload_bytes_status)?;
        let command = UploadFile::new(directory, file_name, file_bytes);
        let file_system = self.state.file_system;
        let uploaded = FileOperationAdmission::run_permitted(permit, move || async move {
            upload_file::execute(command, &file_system)
        })
        .await
        .map_err(file_operation_status)?
        .map_err(upload_file_status)?;
        Ok(Response::new(UploadFileResponse {
            path: host_path::to_text(&uploaded.path),
            size_bytes: uploaded.size,
        }))
    }

    async fn create_upload_session(
        &self,
        request: Request<CreateUploadSessionRequest>,
    ) -> Result<Response<CreateUploadSessionResponse>, Status> {
        upload_sessions::create(&self.state, request).await
    }

    async fn append_upload_chunk(
        &self,
        request: Request<AppendUploadChunkRequest>,
    ) -> Result<Response<AppendUploadChunkResponse>, Status> {
        upload_sessions::append(&self.state, request).await
    }

    async fn get_upload_session(
        &self,
        request: Request<GetUploadSessionRequest>,
    ) -> Result<Response<GetUploadSessionResponse>, Status> {
        upload_sessions::get(&self.state, request).await
    }

    async fn commit_upload_session(
        &self,
        request: Request<CommitUploadSessionRequest>,
    ) -> Result<Response<CommitUploadSessionResponse>, Status> {
        upload_sessions::commit(&self.state, request).await
    }

    async fn delete_upload_session(
        &self,
        request: Request<DeleteUploadSessionRequest>,
    ) -> Result<Response<DeleteUploadSessionResponse>, Status> {
        upload_sessions::delete(&self.state, request).await
    }
}

fn decode_upload_directory(path: String) -> Result<UploadDirectoryPath, Status> {
    UploadDirectoryPath::try_new(path.into()).map_err(|error| {
        let path = host_path::to_text(&error.into_path());
        status(
            Code::InvalidArgument,
            "upload destination path must be absolute",
            ErrorDetail {
                path: Some(path),
                ..error_detail(ErrorReason::PathMustBeAbsolute)
            },
        )
    })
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
        path: host_path::to_text(&path),
    }
}

fn encode_directory_listing(listing: DirectoryListing) -> pb::DirectoryListing {
    pb::DirectoryListing {
        path: host_path::to_text(&listing.path),
        parent: listing.parent.map(|path| host_path::to_text(&path)),
        entries: listing.entries.into_iter().map(encode_entry).collect(),
        next_page_token: listing.next_page_token,
    }
}

fn decode_read_file(request: ReadFileRequest) -> Result<ReadFile, Status> {
    let path = mimux_models::files::AbsoluteFilePath::try_new(request.path)
        .map_err(|error| read_file_status(error.into()))?;
    let version_known = request
        .version_known
        .map(FileVersion::try_new)
        .transpose()
        .map_err(|_| invalid_argument("version_known"))?;
    Ok(ReadFile {
        path: Some(path),
        preview: request.preview.map(|bounds| FilePreviewBounds {
            text_bytes_max: bounds.text_bytes_max,
            image_edge_pixels_max: NonZeroU32::new(bounds.image_edge_pixels_max),
        }),
        version_known,
    })
}

fn encode_read_file(read: FileRead) -> ReadFileResponse {
    let (data_kind, content_type, contents) = match read.content {
        FileReadContent::Whole(contents) => (ReadFileDataKind::Whole, None, Some(contents)),
        FileReadContent::Start(contents) => (ReadFileDataKind::Start, None, Some(contents)),
        FileReadContent::DownscaledImage(contents) => {
            (ReadFileDataKind::DownscaledImage, None, Some(contents))
        }
        FileReadContent::MetadataOnly { content_type } => {
            (ReadFileDataKind::MetadataOnly, Some(content_type), None)
        }
        FileReadContent::Unchanged => (ReadFileDataKind::Unchanged, None, None),
    };
    let mut response = ReadFileResponse {
        content_type: content_type.unwrap_or_default(),
        data_kind: i32::from(data_kind),
        size_bytes: Some(read.size_bytes),
        version: read.version.map(FileVersion::into_inner),
        ..ReadFileResponse::default()
    };
    if let Some(contents) = contents {
        response.syntax_highlight = contents
            .syntax_tokens
            .as_deref()
            .and_then(encode_syntax_highlight);
        response.content_type = contents.content_type;
        response.data = contents.bytes;
    }
    response
}

fn encode_entry(entry: DirectoryEntry) -> FileEntry {
    FileEntry {
        name: entry.name,
        kind: encode_entry_kind(entry.kind),
        size_bytes: entry.size,
        modified_unix_seconds: entry.modified,
    }
}

/// Sends each root once, since results share a few roots and derive their paths and names.
fn encode_search_file_entries(
    entries: Vec<search_files::SearchFileEntry>,
) -> (Vec<pb::SearchFileRoot>, Vec<pb::SearchFileEntry>) {
    let mut roots = Vec::<pb::SearchFileRoot>::new();
    let entries = entries
        .into_iter()
        .map(|entry| {
            let path = host_path::to_text(&entry.root_path);
            let project_id = entry.project_id.map(ProjectId::into_inner);
            let root_index = roots
                .iter()
                .position(|root| root.path == path && root.project_id == project_id)
                .unwrap_or_else(|| {
                    roots.push(pb::SearchFileRoot { path, project_id });
                    roots.len() - 1
                });
            pb::SearchFileEntry {
                root_index: u32::try_from(root_index).unwrap_or(u32::MAX),
                relative_path: entry.relative_path,
                kind: encode_entry_kind(entry.kind),
            }
        })
        .collect();
    (roots, entries)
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

/// Returns `None` if a range exceeds 32 bits, which the application's highlighting cap rules out.
fn encode_syntax_highlight(tokens: &[SyntaxToken]) -> Option<pb::SyntaxHighlight> {
    let mut highlight = pb::SyntaxHighlight {
        token_byte_gaps: Vec::with_capacity(tokens.len()),
        token_byte_lengths: Vec::with_capacity(tokens.len()),
        token_classes: Vec::with_capacity(tokens.len()),
    };
    let mut previous_end = 0;
    for token in tokens {
        let gap = token.byte_start().checked_sub(previous_end)?;
        highlight.token_byte_gaps.push(u32::try_from(gap).ok()?);
        highlight
            .token_byte_lengths
            .push(u32::try_from(token.byte_range().len()).ok()?);
        highlight
            .token_classes
            .push(encode_syntax_token_class(token.class()));
        previous_end = token.byte_end();
    }
    Some(highlight)
}

fn encode_syntax_token_class(class: SyntaxTokenClass) -> i32 {
    i32::from(match class {
        SyntaxTokenClass::Keyword => pb::SyntaxTokenClass::Keyword,
        SyntaxTokenClass::String => pb::SyntaxTokenClass::String,
        SyntaxTokenClass::Comment => pb::SyntaxTokenClass::Comment,
        SyntaxTokenClass::Type => pb::SyntaxTokenClass::Type,
        SyntaxTokenClass::Function => pb::SyntaxTokenClass::Function,
        SyntaxTokenClass::Number => pb::SyntaxTokenClass::Number,
        SyntaxTokenClass::Constant => pb::SyntaxTokenClass::Constant,
        SyntaxTokenClass::Operator => pb::SyntaxTokenClass::Operator,
        SyntaxTokenClass::Tag => pb::SyntaxTokenClass::Tag,
        SyntaxTokenClass::Variable => pb::SyntaxTokenClass::Variable,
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
        ListDirectoryError::QuickReadDisabled { session_name } => status(
            Code::FailedPrecondition,
            "the session's project disables quick-read",
            ErrorDetail {
                session_name: Some(session_name.into_inner()),
                ..error_detail(ErrorReason::QuickReadDisabled)
            },
        ),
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
    }
}

pub(super) fn file_operation_status(error: FileOperationError) -> Status {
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
        UploadProjectFileError::ProjectPaused => status(
            Code::FailedPrecondition,
            "project is paused",
            error_detail(ErrorReason::ProjectAlreadyPaused),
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

async fn upload_remote_project_file_status(
    remote_hosts: &RemoteHosts,
    host: &RemoteHost,
    contact_started_at: Instant,
    error: UploadRemoteProjectFileError,
) -> Status {
    match error {
        UploadRemoteProjectFileError::UnknownHost(_) => invalid_argument("host"),
        UploadRemoteProjectFileError::HostUnavailable(unavailable) => {
            unavailable_hosts::refused(remote_hosts, *unavailable)
        }
        UploadRemoteProjectFileError::Remote(RemoteProjectUploadError::Unreachable(
            unreachable,
        )) => {
            unavailable_hosts::unreachable(remote_hosts, host, contact_started_at, unreachable)
                .await
        }
        UploadRemoteProjectFileError::Remote(RemoteProjectUploadError::NotFound(reason)) => {
            Status::not_found(reason)
        }
        UploadRemoteProjectFileError::Remote(
            RemoteProjectUploadError::Refused(reason)
            | RemoteProjectUploadError::Unsupported(reason),
        ) => Status::failed_precondition(reason),
        UploadRemoteProjectFileError::Remote(RemoteProjectUploadError::Unavailable(reason)) => {
            Status::unavailable(reason)
        }
        UploadRemoteProjectFileError::Remote(RemoteProjectUploadError::Failed(error)) => {
            logged_status(
                "project upload on a remote host failed",
                &format!("{error:#}"),
                Code::Internal,
                "project upload failed",
                error_detail(ErrorReason::Unexpected),
            )
        }
    }
}
