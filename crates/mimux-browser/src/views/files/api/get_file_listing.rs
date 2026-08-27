use std::time::Duration;

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use mimux_client::{MimuxClient, request};
use mimux_models::{ProjectMuxSessionName, ProjectName};
use mimux_wire::v1::{self, GetFileListingRequest, file_listing};

use crate::shared::grpc::{EndpointApiError, endpoint_error, invalid_response};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::views::files) struct GetFileListing {
    pub(in crate::views::files) path: Option<String>,
    pub(in crate::views::files) generation: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::views::files) enum FileEntryKind {
    Directory,
    File,
    SymlinkDirectory,
    SymlinkFile,
    Other,
}

impl FileEntryKind {
    pub(in crate::views::files) const fn is_dir_like(self) -> bool {
        matches!(self, Self::Directory | Self::SymlinkDirectory)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::files) struct FileEntry {
    pub(in crate::views::files) name: String,
    pub(in crate::views::files) kind: FileEntryKind,
    pub(in crate::views::files) size: Option<u64>,
    pub(in crate::views::files) modified: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::files) struct ProfileFileFilterRoot {
    pub(in crate::views::files) project_name: ProjectName,
    pub(in crate::views::files) path: String,
    pub(in crate::views::files) project_mux_session_name: ProjectMuxSessionName,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::files) enum FileListing {
    ProfileFilter {
        roots: Vec<ProfileFileFilterRoot>,
    },
    Directory {
        path: String,
        parent: Option<String>,
        filter_root: Option<ProfileFileFilterRoot>,
        entries: Vec<FileEntry>,
    },
}

pub(in crate::views::files) type FileListingResource =
    LocalResource<(u64, Result<FileListing, ListFilesRequestError>)>;
pub(in crate::views::files) type ListFilesRequestError = EndpointApiError;

fn list_directory_query()
-> QueryScopeLocal<GetFileListing, (u64, Result<FileListing, ListFilesRequestError>)> {
    QueryScopeLocal::new(list_directory_with_generation)
        .with_options(QueryOptions::new().with_stale_time(Duration::from_secs(30)))
}

pub(in crate::views::files) fn use_list_directory(
    request: impl Fn() -> GetFileListing + 'static,
) -> FileListingResource {
    expect_context::<QueryClient>().local_resource(list_directory_query(), request)
}

pub(in crate::views::files) fn list_directory(
    path: String,
) -> impl Future<Output = Result<FileListing, ListFilesRequestError>> {
    let grpc_client = expect_context::<MimuxClient>();
    async move { list_directory_with_client(&grpc_client, Some(path)).await }
}

async fn list_directory_with_generation(
    request_value: GetFileListing,
) -> (u64, Result<FileListing, ListFilesRequestError>) {
    let generation = request_value.generation;
    let grpc_client = expect_context::<MimuxClient>();
    let result = list_directory_with_client(&grpc_client, request_value.path).await;
    (generation, result)
}

async fn list_directory_with_client(
    grpc_client: &MimuxClient,
    path: Option<String>,
) -> Result<FileListing, ListFilesRequestError> {
    let response = grpc_client
        .files()
        .get_file_listing(request(GetFileListingRequest { path }))
        .await
        .map_err(endpoint_error)?
        .into_inner()
        .listing
        .ok_or_else(invalid_response)?;
    decode_listing(response).ok_or_else(invalid_response)
}

fn decode_listing(listing: v1::FileListing) -> Option<FileListing> {
    match listing.value? {
        file_listing::Value::ProfileFilter(profile_filter) => Some(FileListing::ProfileFilter {
            roots: profile_filter
                .roots
                .into_iter()
                .map(decode_filter_root)
                .collect::<Option<Vec<_>>>()?,
        }),
        file_listing::Value::Directory(directory) => {
            let filter_root = match directory.filter_root {
                Some(root) => Some(decode_filter_root(root)?),
                None => None,
            };
            Some(FileListing::Directory {
                path: directory.path,
                parent: directory.parent,
                filter_root,
                entries: directory
                    .entries
                    .into_iter()
                    .map(decode_entry)
                    .collect::<Option<Vec<_>>>()?,
            })
        }
    }
}

fn decode_filter_root(
    root: mimux_wire::v1::ProfileFileFilterRoot,
) -> Option<ProfileFileFilterRoot> {
    Some(ProfileFileFilterRoot {
        project_name: ProjectName::try_new(root.project_name).ok()?,
        path: root.path,
        project_mux_session_name: ProjectMuxSessionName::try_new(root.project_mux_session_name)
            .ok()?,
    })
}

fn decode_entry(entry: v1::FileEntry) -> Option<FileEntry> {
    let kind = match v1::FileEntryKind::try_from(entry.kind).ok()? {
        v1::FileEntryKind::Unspecified => return None,
        v1::FileEntryKind::Directory => FileEntryKind::Directory,
        v1::FileEntryKind::File => FileEntryKind::File,
        v1::FileEntryKind::SymlinkDirectory => FileEntryKind::SymlinkDirectory,
        v1::FileEntryKind::SymlinkFile => FileEntryKind::SymlinkFile,
        v1::FileEntryKind::Other => FileEntryKind::Other,
    };
    Some(FileEntry {
        name: entry.name,
        kind,
        size: entry.size_bytes,
        modified: entry.modified_unix_seconds,
    })
}
