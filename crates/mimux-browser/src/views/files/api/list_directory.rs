use std::time::Duration;

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use mimux_client::{MimuxClient, request};
use mimux_models::ProjectId;
use mimux_wire::v1::{self, HomeDirectory, ListDirectoryRequest, list_directory_request};

use crate::shared::grpc::RequestError;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::views::files) enum DirectoryTarget {
    Home,
    AbsolutePath(String),
    Project { project_id: ProjectId, path: String },
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::views::files) struct ListDirectory {
    pub(in crate::views::files) target: DirectoryTarget,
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
pub(in crate::views::files) struct DirectoryListing {
    pub(in crate::views::files) path: String,
    pub(in crate::views::files) parent: Option<String>,
    pub(in crate::views::files) entries: Vec<FileEntry>,
}

pub(in crate::views::files) type DirectoryListingResource =
    LocalResource<(u64, Result<DirectoryListing, RequestError>)>;

fn list_directory_query()
-> QueryScopeLocal<ListDirectory, (u64, Result<DirectoryListing, RequestError>)> {
    QueryScopeLocal::new(list_directory_with_generation)
        .with_options(QueryOptions::new().with_stale_time(Duration::from_secs(30)))
}

pub(in crate::views::files) fn use_list_directory(
    query: impl Fn() -> ListDirectory + 'static,
) -> DirectoryListingResource {
    expect_context::<QueryClient>().local_resource(list_directory_query(), query)
}

pub(in crate::views::files) fn list_directory(
    path: String,
) -> impl Future<Output = Result<DirectoryListing, RequestError>> {
    let grpc_client = expect_context::<MimuxClient>();
    async move { list_directory_with_client(&grpc_client, DirectoryTarget::AbsolutePath(path)).await }
}

async fn list_directory_with_generation(
    query: ListDirectory,
) -> (u64, Result<DirectoryListing, RequestError>) {
    let generation = query.generation;
    let grpc_client = expect_context::<MimuxClient>();
    let result = list_directory_with_client(&grpc_client, query.target).await;
    (generation, result)
}

async fn list_directory_with_client(
    grpc_client: &MimuxClient,
    target: DirectoryTarget,
) -> Result<DirectoryListing, RequestError> {
    let target = match target {
        DirectoryTarget::Home => list_directory_request::Target::Home(HomeDirectory {}),
        DirectoryTarget::AbsolutePath(path) => list_directory_request::Target::AbsolutePath(path),
        DirectoryTarget::Project { project_id, path } => {
            list_directory_request::Target::Project(v1::ProjectDirectory {
                project_id: project_id.to_string(),
                path,
            })
        }
    };
    let directory = grpc_client
        .files()
        .list_directory(request(ListDirectoryRequest {
            target: Some(target),
        }))
        .await?
        .into_inner()
        .directory
        .ok_or_else(RequestError::invalid_response)?;
    decode_directory(directory).ok_or(RequestError::InvalidResponse)
}

fn decode_directory(directory: v1::DirectoryListing) -> Option<DirectoryListing> {
    Some(DirectoryListing {
        path: directory.path,
        parent: directory.parent,
        entries: directory
            .entries
            .into_iter()
            .map(decode_entry)
            .collect::<Option<Vec<_>>>()?,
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
