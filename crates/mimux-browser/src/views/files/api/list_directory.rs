use std::{sync::Arc, time::Duration};

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use mimux_client::{MimuxClient, request};
use mimux_models::ProjectId;
use mimux_wire::pb::{self, HomeDirectory, ListDirectoryRequest, list_directory_request};

use crate::shared::grpc::RequestError;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::views::files) enum DirectoryTarget {
    Home,
    AbsolutePath(String),
    Project { project_id: ProjectId, path: String },
    ProjectUploads { project_id: ProjectId, path: String },
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::views::files) struct ListDirectory {
    pub(in crate::views::files) target: DirectoryTarget,
    pub(in crate::views::files) generation: u64,
    pub(in crate::views::files) show_hidden_files: bool,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(in crate::views::files) enum FileEntryKind {
    Directory,
    File,
    SymlinkDirectory,
    SymlinkFile,
    Other,
}

impl FileEntryKind {
    /// Decodes a wire kind, rejecting unknown and unspecified values.
    pub(in crate::views::files) fn decode(raw: i32) -> Option<Self> {
        match pb::FileEntryKind::try_from(raw).ok()? {
            pb::FileEntryKind::Unspecified => None,
            pb::FileEntryKind::Directory => Some(Self::Directory),
            pb::FileEntryKind::File => Some(Self::File),
            pb::FileEntryKind::SymlinkDirectory => Some(Self::SymlinkDirectory),
            pb::FileEntryKind::SymlinkFile => Some(Self::SymlinkFile),
            pb::FileEntryKind::Other => Some(Self::Other),
        }
    }

    pub(in crate::views::files) const fn is_dir_like(self) -> bool {
        matches!(self, Self::Directory | Self::SymlinkDirectory)
    }

    pub(in crate::views::files) const fn is_openable(self) -> bool {
        !matches!(self, Self::Other)
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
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
    pub(in crate::views::files) next_page_token: Option<String>,
}

pub(in crate::views::files) type DirectoryListingResource =
    LocalResource<(ListDirectory, Result<Arc<DirectoryListing>, RequestError>)>;

fn list_directory_query()
-> QueryScopeLocal<ListDirectory, (ListDirectory, Result<Arc<DirectoryListing>, RequestError>)> {
    QueryScopeLocal::new(list_directory_with_generation)
        .with_options(QueryOptions::new().with_stale_time(Duration::from_mins(5)))
}

pub(in crate::views::files) fn use_directory_fetching(
    query: impl Fn() -> ListDirectory + 'static,
) -> Signal<bool> {
    expect_context::<QueryClient>().subscribe_is_fetching_local(list_directory_query(), query)
}

pub(in crate::views::files) fn use_list_directory(
    query: impl Fn() -> ListDirectory + 'static,
) -> DirectoryListingResource {
    expect_context::<QueryClient>().local_resource(list_directory_query(), query)
}

pub(in crate::views::files) fn list_directory(
    query: ListDirectory,
) -> impl Future<Output = Result<Arc<DirectoryListing>, RequestError>> {
    let query_client = expect_context::<QueryClient>();
    ScopedFuture::new(async move {
        query_client
            .fetch_query_local(list_directory_query(), query)
            .await
            .1
    })
}

pub(in crate::views::files) fn list_directory_page(
    target: DirectoryTarget,
    show_hidden_files: bool,
    token: String,
) -> impl Future<Output = Result<DirectoryListing, RequestError>> {
    let grpc_client = expect_context::<MimuxClient>();
    async move { list_directory_with_client(&grpc_client, target, show_hidden_files, Some(token)).await }
}

async fn list_directory_with_generation(
    query: ListDirectory,
) -> (ListDirectory, Result<Arc<DirectoryListing>, RequestError>) {
    let grpc_client = expect_context::<MimuxClient>();
    let result = list_directory_with_client(
        &grpc_client,
        query.target.clone(),
        query.show_hidden_files,
        None,
    )
    .await;
    (query, result.map(Arc::new))
}

async fn list_directory_with_client(
    grpc_client: &MimuxClient,
    target: DirectoryTarget,
    show_hidden_files: bool,
    page_token: Option<String>,
) -> Result<DirectoryListing, RequestError> {
    let target = match target {
        DirectoryTarget::Home => list_directory_request::Target::Home(HomeDirectory {}),
        DirectoryTarget::AbsolutePath(path) => list_directory_request::Target::AbsolutePath(path),
        DirectoryTarget::ProjectUploads { project_id, path } => {
            list_directory_request::Target::ProjectUploads(pb::ProjectDirectory {
                project_id: project_id.to_string(),
                path,
            })
        }
        DirectoryTarget::Project { project_id, path } => {
            list_directory_request::Target::Project(pb::ProjectDirectory {
                project_id: project_id.to_string(),
                path,
            })
        }
    };
    let directory = grpc_client
        .files()
        .list_directory(request(ListDirectoryRequest {
            target: Some(target),
            page_token,
            show_hidden_files,
            ..Default::default()
        }))
        .await?
        .into_inner()
        .directory
        .ok_or_else(RequestError::invalid_response)?;
    decode_directory(directory).ok_or(RequestError::InvalidResponse)
}

fn decode_directory(directory: pb::DirectoryListing) -> Option<DirectoryListing> {
    Some(DirectoryListing {
        path: directory.path,
        parent: directory.parent,
        next_page_token: directory.next_page_token,
        entries: directory
            .entries
            .into_iter()
            .map(decode_entry)
            .collect::<Option<Vec<_>>>()?,
    })
}

fn decode_entry(entry: pb::FileEntry) -> Option<FileEntry> {
    Some(FileEntry {
        kind: FileEntryKind::decode(entry.kind)?,
        name: entry.name,
        size: entry.size_bytes,
        modified: entry.modified_unix_seconds,
    })
}
