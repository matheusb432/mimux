//! A session's files as the window reaches them through the server, on the window's runtime so
//! awaiting a result on the GTK main thread leaves it free: the path under a terminal cell, a
//! file's preview, and a folder's entries, each on the session's own machine, and a local copy of
//! another host's file for this machine's applications. Dropping a pending future cancels its
//! request.

use std::{future::Future, ops::Range, path::PathBuf};

use mimux_client::{MimuxClient, RpcError, host_request, read_file_request};
use mimux_models::{
    HostSession, RemoteHost, RemoteHostUnavailable,
    files::AbsoluteFilePath,
    terminal::{TerminalCell, TerminalPathKind, TerminalRowCells},
};
use mimux_wire::pb;
use tokio::sync::watch;
use tokio_util::task::AbortOnDropHandle;

use crate::{
    file_preview::FilePreview, remote_file_copies::RemoteFileCopies,
    window_shell::status_card::refused_host,
};

/// The server's largest listing page.
const FOLDER_PAGE_ENTRIES_MAX: u32 = 500;
/// Bounds the pages one folder reads, so a huge folder shows its first entries.
const FOLDER_PAGES_MAX: usize = 4;

#[derive(Clone)]
pub struct SessionFiles {
    /// The window's client; empty until the server first answers a window that started without
    /// it, and requests made meanwhile wait for it.
    client: watch::Receiver<Option<MimuxClient>>,
    runtime: tokio::runtime::Handle,
}

/// Gives a window's [`SessionFiles`] its client once the server first answers.
pub struct SessionFilesConnection(watch::Sender<Option<MimuxClient>>);

impl SessionFilesConnection {
    pub fn connect(&self, client: MimuxClient) {
        self.0.send_replace(Some(client));
    }
}

/// A file or folder a session's machine confirmed under a terminal cell.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedTerminalPath {
    pub path: AbsoluteFilePath,
    pub kind: TerminalPathKind,
    /// The path's columns in the row, ending before the first column after it.
    pub columns: Range<u16>,
}

/// A folder's subfolders and the files its session's quick-read policy shows, folders first.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FolderListing {
    pub entries: Vec<FolderEntry>,
    /// Whether entries past [`FOLDER_PAGES_MAX`] pages were left out.
    pub truncated: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FolderEntry {
    pub name: String,
    pub kind: TerminalPathKind,
    pub size_bytes: Option<u64>,
}

#[derive(Debug, thiserror::Error)]
pub enum ResolveTerminalPathError {
    #[error("the server returned an invalid path")]
    InvalidPath,
    #[error("resolving the path failed: {0}")]
    Rpc(RpcError),
    #[error("the background runtime stopped before resolving the path")]
    Stopped,
}

#[derive(Debug, thiserror::Error)]
pub enum ListFolderError {
    #[error("the folder no longer exists")]
    NotFound,
    #[error("reading the folder was denied")]
    AccessDenied,
    #[error("this session's project turned quick-read off")]
    QuickReadDisabled,
    #[error("{} isn't answering, so the folder wasn't loaded", .0.host())]
    HostUnavailable(Box<RemoteHostUnavailable>),
    #[error("listing the folder failed: {0}")]
    Rpc(RpcError),
    #[error("the background runtime stopped before listing the folder")]
    Stopped,
}

/// Why the session's machine did not read a file, for a preview or a copy alike.
#[derive(Debug, thiserror::Error)]
pub enum ReadFileError {
    #[error("the file no longer exists")]
    NotFound,
    #[error("reading the file was denied")]
    AccessDenied,
    #[error("the path is not a file")]
    NotFile,
    #[error("the file is larger than a read can bring")]
    TooLarge,
    #[error("{} isn't answering, so the file wasn't loaded", .0.host())]
    HostUnavailable(Box<RemoteHostUnavailable>),
    #[error("reading the file failed: {0}")]
    Rpc(RpcError),
}

#[derive(Debug, thiserror::Error)]
pub enum ReadFilePreviewError {
    #[error(transparent)]
    Read(#[from] ReadFileError),
    #[error("the background runtime stopped before reading the file")]
    Stopped,
}

#[derive(Debug, thiserror::Error)]
pub enum CopyHostFileError {
    #[error(transparent)]
    Read(#[from] ReadFileError),
    #[error("the host sent only part of the file")]
    Partial,
    #[error("storing the copy failed: {0}")]
    Store(std::io::Error),
    #[error("the background runtime stopped before copying the file")]
    Stopped,
}

impl SessionFiles {
    #[must_use]
    pub fn new(client: MimuxClient, runtime: tokio::runtime::Handle) -> Self {
        Self {
            client: watch::Sender::new(Some(client)).subscribe(),
            runtime,
        }
    }

    /// Files whose requests wait until `connection` gives them the client.
    #[must_use]
    pub fn awaiting_server(runtime: tokio::runtime::Handle) -> (Self, SessionFilesConnection) {
        let (connection, client) = watch::channel(None);
        (Self { client, runtime }, SessionFilesConnection(connection))
    }

    /// Resolves the path-shaped token covering `cell` in `row_cells`, a row of `session`'s
    /// terminal; `None` when the session's machine offers nothing there.
    pub fn resolve_path(
        &self,
        session: &HostSession,
        row_cells: TerminalRowCells,
        cell: TerminalCell,
    ) -> impl Future<Output = Result<Option<ResolvedTerminalPath>, ResolveTerminalPathError>> + 'static
    {
        let clients = self.client.clone();
        let message = pb::ResolveTerminalPathRequest {
            session_name: session.name().to_string(),
            host: host_name(session),
            row_cells: row_cells.into_cells(),
            column: u32::from(cell.column),
            row: u32::from(cell.row),
        };
        let resolve = AbortOnDropHandle::new(self.runtime.spawn(async move {
            let client = connected(clients)
                .await
                .ok_or(ResolveTerminalPathError::Stopped)?;
            let response = client
                .terminal_sessions()
                .resolve_terminal_path(host_request(message))
                .await
                .map_err(|status| ResolveTerminalPathError::Rpc(RpcError::from(status)))?
                .into_inner();
            response.path.map(resolved_path).transpose()
        }));
        async move {
            resolve
                .await
                .map_err(|_| ResolveTerminalPathError::Stopped)?
        }
    }

    /// Reads and prepares `path` on `session`'s machine; the request's own deadline bounds the
    /// wait.
    pub fn read_file(
        &self,
        session: &HostSession,
        path: AbsoluteFilePath,
    ) -> impl Future<Output = Result<FilePreview, ReadFilePreviewError>> + 'static {
        let clients = self.client.clone();
        let host = host_name(session);
        let read = AbortOnDropHandle::new(self.runtime.spawn(async move {
            let client = connected(clients)
                .await
                .ok_or(ReadFilePreviewError::Stopped)?;
            let response = client
                .files()
                .read_file(read_file_request(
                    pb::ReadFileRequest {
                        path: path.as_str().to_owned(),
                        host,
                        preview: Some(crate::file_preview::READ_PREVIEW_BOUNDS),
                        version_known: None,
                    },
                    None,
                ))
                .await
                .map_err(|status| ReadFileError::from(RpcError::from(status)))?
                .into_inner();
            Ok(FilePreview::from_response(path, response))
        }));
        async move { read.await.map_err(|_| ReadFilePreviewError::Stopped)? }
    }

    /// Reads all of `path` on `host` through that host's Mimux and stores it among `copies`,
    /// returning the copy's path; `size_bytes`, when the caller knows it, tightens the read's
    /// deadline.
    pub fn copy_from_host(
        &self,
        host: RemoteHost,
        path: AbsoluteFilePath,
        size_bytes: Option<u64>,
        copies: RemoteFileCopies,
    ) -> impl Future<Output = Result<PathBuf, CopyHostFileError>> + 'static {
        let clients = self.client.clone();
        let copy = AbortOnDropHandle::new(self.runtime.spawn(async move {
            let client = connected(clients).await.ok_or(CopyHostFileError::Stopped)?;
            let response = client
                .files()
                .read_file(read_file_request(
                    pb::ReadFileRequest {
                        path: path.as_str().to_owned(),
                        host: Some(host.as_ref().to_owned()),
                        preview: None,
                        version_known: None,
                    },
                    size_bytes,
                ))
                .await
                .map_err(|status| ReadFileError::from(RpcError::from(status)))?
                .into_inner();
            if !is_whole(&response) {
                return Err(CopyHostFileError::Partial);
            }
            tokio::task::spawn_blocking(move || copies.store(&host, &path, &response.data))
                .await
                .map_err(|_| CopyHostFileError::Stopped)?
                .map_err(CopyHostFileError::Store)
        }));
        async move { copy.await.map_err(|_| CopyHostFileError::Stopped)? }
    }

    /// Lists `folder` on `session`'s machine under the session's quick-read policy, reading at
    /// most [`FOLDER_PAGES_MAX`] pages.
    pub fn list_folder(
        &self,
        session: &HostSession,
        folder: AbsoluteFilePath,
    ) -> impl Future<Output = Result<FolderListing, ListFolderError>> + 'static {
        let clients = self.client.clone();
        let target =
            pb::list_directory_request::Target::TerminalSession(pb::TerminalSessionDirectory {
                session_name: session.name().to_string(),
                host: host_name(session),
                path: folder.into_inner(),
            });
        let list = AbortOnDropHandle::new(self.runtime.spawn(async move {
            let client = connected(clients).await.ok_or(ListFolderError::Stopped)?;
            list_pages(client, target).await
        }));
        async move { list.await.map_err(|_| ListFolderError::Stopped)? }
    }
}

/// The window's client once the server answered; `None` once the window stopped waiting for it.
async fn connected(mut clients: watch::Receiver<Option<MimuxClient>>) -> Option<MimuxClient> {
    clients
        .wait_for(Option::is_some)
        .await
        .ok()
        .and_then(|client| client.clone())
}

async fn list_pages(
    client: MimuxClient,
    target: pb::list_directory_request::Target,
) -> Result<FolderListing, ListFolderError> {
    let mut listing = FolderListing::default();
    let mut page_token = None;
    for _ in 0..FOLDER_PAGES_MAX {
        let directory = client
            .files()
            .list_directory(host_request(pb::ListDirectoryRequest {
                target: Some(target.clone()),
                page_size: FOLDER_PAGE_ENTRIES_MAX,
                page_token: page_token.take(),
                show_hidden_files: false,
            }))
            .await
            .map_err(|status| ListFolderError::from(RpcError::from(status)))?
            .into_inner()
            .directory
            .unwrap_or_default();
        listing
            .entries
            .extend(directory.entries.into_iter().filter_map(folder_entry));
        page_token = directory.next_page_token;
        if page_token.is_none() {
            return Ok(listing);
        }
    }
    listing.truncated = true;
    Ok(listing)
}

/// A read without preview bounds sends the whole file; a host whose Mimux predates data kinds
/// leaves the kind unspecified.
fn is_whole(response: &pb::ReadFileResponse) -> bool {
    matches!(
        pb::ReadFileDataKind::try_from(response.data_kind),
        Ok(pb::ReadFileDataKind::Whole | pb::ReadFileDataKind::Unspecified)
    )
}

fn host_name(session: &HostSession) -> Option<String> {
    session.host().map(|host| host.as_ref().to_owned())
}

fn resolved_path(path: pb::TerminalPath) -> Result<ResolvedTerminalPath, ResolveTerminalPathError> {
    let kind = match pb::TerminalPathKind::try_from(path.kind) {
        Ok(pb::TerminalPathKind::File) => TerminalPathKind::File,
        Ok(pb::TerminalPathKind::Directory) => TerminalPathKind::Directory,
        Ok(pb::TerminalPathKind::Unspecified) | Err(_) => {
            return Err(ResolveTerminalPathError::InvalidPath);
        }
    };
    let column =
        |column: u32| u16::try_from(column).map_err(|_| ResolveTerminalPathError::InvalidPath);
    let columns = column(path.column_start)?..column(path.column_end)?;
    if columns.is_empty() {
        return Err(ResolveTerminalPathError::InvalidPath);
    }
    Ok(ResolvedTerminalPath {
        path: AbsoluteFilePath::try_new(path.path)
            .map_err(|_| ResolveTerminalPathError::InvalidPath)?,
        kind,
        columns,
    })
}

/// Folders, linked or not, descend and files open; other entries have no action.
fn folder_entry(entry: pb::FileEntry) -> Option<FolderEntry> {
    let kind = match pb::FileEntryKind::try_from(entry.kind).ok()? {
        pb::FileEntryKind::Directory | pb::FileEntryKind::SymlinkDirectory => {
            TerminalPathKind::Directory
        }
        pb::FileEntryKind::File | pb::FileEntryKind::SymlinkFile => TerminalPathKind::File,
        pb::FileEntryKind::Other | pb::FileEntryKind::Unspecified => return None,
    };
    Some(FolderEntry {
        name: entry.name,
        kind,
        size_bytes: entry.size_bytes,
    })
}

impl From<RpcError> for ReadFileError {
    fn from(error: RpcError) -> Self {
        if let Some(unavailable) = refused_host(&error) {
            return Self::HostUnavailable(Box::new(unavailable));
        }
        match error.reason() {
            Some(pb::ErrorReason::NotFound) => Self::NotFound,
            Some(pb::ErrorReason::AccessDenied) => Self::AccessDenied,
            Some(pb::ErrorReason::NotFile) => Self::NotFile,
            Some(pb::ErrorReason::FileTooLarge) => Self::TooLarge,
            _ => Self::Rpc(error),
        }
    }
}

impl From<RpcError> for ListFolderError {
    fn from(error: RpcError) -> Self {
        if let Some(unavailable) = refused_host(&error) {
            return Self::HostUnavailable(Box::new(unavailable));
        }
        match error.reason() {
            Some(pb::ErrorReason::NotFound) => Self::NotFound,
            Some(pb::ErrorReason::AccessDenied) => Self::AccessDenied,
            Some(pb::ErrorReason::QuickReadDisabled) => Self::QuickReadDisabled,
            _ => Self::Rpc(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolved_paths_need_a_kind_columns_and_an_absolute_path() {
        let path = |path: &str, kind: pb::TerminalPathKind, columns: Range<u32>| pb::TerminalPath {
            path: path.to_owned(),
            kind: kind.into(),
            column_start: columns.start,
            column_end: columns.end,
        };
        assert_eq!(
            resolved_path(path("/srv/a.md", pb::TerminalPathKind::File, 3..7)).unwrap(),
            ResolvedTerminalPath {
                path: AbsoluteFilePath::try_new("/srv/a.md".to_owned()).unwrap(),
                kind: TerminalPathKind::File,
                columns: 3..7,
            }
        );
        for invalid in [
            path("/srv", pb::TerminalPathKind::Unspecified, 0..4),
            path("srv", pb::TerminalPathKind::Directory, 0..3),
            path("/srv", pb::TerminalPathKind::Directory, 4..4),
            path("/srv", pb::TerminalPathKind::Directory, 0..70_000),
        ] {
            assert!(resolved_path(invalid).is_err());
        }
    }

    #[test]
    fn listings_keep_folders_and_files_and_skip_other_entries() {
        let entry = |name: &str, kind: pb::FileEntryKind| pb::FileEntry {
            name: name.to_owned(),
            kind: kind.into(),
            size_bytes: Some(4),
            modified_unix_seconds: None,
        };
        let kinds: Vec<_> = [
            entry("linked", pb::FileEntryKind::SymlinkDirectory),
            entry("a.md", pb::FileEntryKind::File),
            entry("socket", pb::FileEntryKind::Other),
        ]
        .into_iter()
        .filter_map(folder_entry)
        .map(|entry| (entry.name, entry.kind))
        .collect();
        assert_eq!(
            kinds,
            [
                ("linked".to_owned(), TerminalPathKind::Directory),
                ("a.md".to_owned(), TerminalPathKind::File),
            ]
        );
    }
}
