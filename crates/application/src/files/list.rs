//! `GET /fs/list`: list one canonical directory path with the same sorting and
//! entry classification policy the Files tab already expects.

use std::time::{SystemTime, UNIX_EPOCH};

use thiserror::Error;
use wire::{FsEntry, FsEntryKind, FsListing};

use super::absolute_path;
use crate::ports::{
    FileDirectoryEntry, FileMetadata, FileSystem, FileSystemError, FileSystemErrorKind,
};

#[derive(Debug)]
pub struct ListDir {
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ListDirError {
    #[error("no home directory")]
    NoHomeDirectory,
    #[error("path must be absolute")]
    PathMustBeAbsolute { path: String },
    #[error("{message}")]
    NotFound { path: String, message: String },
    #[error("{message}")]
    PermissionDenied { path: String, message: String },
    #[error("{message}")]
    Unexpected { path: String, message: String },
    #[error("not a directory")]
    NotDirectory { path: String },
}

impl ListDirError {
    #[must_use]
    pub fn path(&self) -> &str {
        match self {
            Self::NoHomeDirectory => "",
            Self::PathMustBeAbsolute { path }
            | Self::NotFound { path, .. }
            | Self::PermissionDenied { path, .. }
            | Self::Unexpected { path, .. }
            | Self::NotDirectory { path } => path,
        }
    }

    fn from_fs(path: String, err: FileSystemError) -> Self {
        match err.kind {
            FileSystemErrorKind::NotFound => Self::NotFound {
                path,
                message: err.message,
            },
            FileSystemErrorKind::PermissionDenied => Self::PermissionDenied {
                path,
                message: err.message,
            },
            FileSystemErrorKind::Unexpected => Self::Unexpected {
                path,
                message: err.message,
            },
        }
    }
}

/// Handles [`ListDir`] over the filesystem port.
#[cqrsy::handler(query)]
pub fn handle(fs: &impl FileSystem, query: ListDir) -> Result<FsListing, ListDirError> {
    let raw = requested_path(fs, query.path)?;
    let requested = absolute_path(&raw)
        .ok_or_else(|| ListDirError::PathMustBeAbsolute { path: raw.clone() })?;
    let canonical = fs
        .canonicalize(&requested)
        .map_err(|err| ListDirError::from_fs(raw.clone(), err))?;
    let metadata = fs
        .metadata(&canonical)
        .map_err(|err| ListDirError::from_fs(raw.clone(), err))?;
    if !metadata.is_dir {
        return Err(ListDirError::NotDirectory { path: raw });
    }

    let mut entries: Vec<FsEntry> = fs
        .read_dir(&canonical)
        .map_err(|err| ListDirError::from_fs(raw.clone(), err))?
        .into_iter()
        .map(to_wire_entry)
        .collect();
    sort_entries(&mut entries);

    Ok(FsListing {
        path: canonical.to_string_lossy().into_owned(),
        parent: canonical
            .parent()
            .map(|parent| parent.to_string_lossy().into_owned()),
        entries,
    })
}

fn requested_path(fs: &impl FileSystem, path: Option<String>) -> Result<String, ListDirError> {
    match path {
        Some(path) => Ok(path),
        None => fs
            .home_dir()
            .map(|path| path.to_string_lossy().into_owned())
            .ok_or(ListDirError::NoHomeDirectory),
    }
}

fn to_wire_entry(entry: FileDirectoryEntry) -> FsEntry {
    let kind = entry_kind(entry.is_symlink, entry.metadata.as_ref());
    let size = entry
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.is_file.then_some(metadata.len));
    let modified = entry
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.modified)
        .and_then(unix_secs);
    FsEntry {
        name: entry.name,
        kind,
        size,
        modified,
    }
}

fn entry_kind(is_symlink: bool, metadata: Option<&FileMetadata>) -> FsEntryKind {
    let is_dir = metadata.is_some_and(|metadata| metadata.is_dir);
    let is_file = metadata.is_some_and(|metadata| metadata.is_file);
    match (is_symlink, is_dir, is_file) {
        (false, true, _) => FsEntryKind::Dir,
        (false, _, true) => FsEntryKind::File,
        (true, true, _) => FsEntryKind::SymlinkDir,
        (true, _, true) => FsEntryKind::SymlinkFile,
        _ => FsEntryKind::Other,
    }
}

fn sort_entries(entries: &mut [FsEntry]) {
    entries.sort_by_cached_key(|entry| (!entry.kind.is_dir_like(), entry.name.to_lowercase()));
}

fn unix_secs(time: SystemTime) -> Option<u64> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|delta| delta.as_secs())
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use cqrsy::Sender;
    use wire::FsEntryKind;

    use super::*;
    use crate::{
        ports::{FileDirectoryEntry, FileMetadata},
        testing::FakeFileSystem,
    };

    fn handler(fs: FakeFileSystem) -> ListDirHandler<FakeFileSystem> {
        ListDirHandler { fs }
    }

    #[test]
    fn lists_home_when_path_missing_and_sorts_entries() {
        let home = "/home/u";
        let canonical = "/real/home/u";
        let got = handler(
            FakeFileSystem::default()
                .with_home(home)
                .with_canonical(home, canonical)
                .with_metadata(
                    canonical,
                    FileMetadata {
                        is_dir: true,
                        is_file: false,
                        len: 0,
                        modified: None,
                    },
                )
                .with_dir_entries(
                    canonical,
                    vec![
                        FileDirectoryEntry {
                            name: "beta.md".into(),
                            is_symlink: false,
                            metadata: Some(FileMetadata {
                                is_dir: false,
                                is_file: true,
                                len: 7,
                                modified: Some(UNIX_EPOCH + Duration::from_secs(12)),
                            }),
                        },
                        FileDirectoryEntry {
                            name: "link".into(),
                            is_symlink: true,
                            metadata: Some(FileMetadata {
                                is_dir: true,
                                is_file: false,
                                len: 0,
                                modified: None,
                            }),
                        },
                        FileDirectoryEntry {
                            name: "Apple.txt".into(),
                            is_symlink: false,
                            metadata: Some(FileMetadata {
                                is_dir: false,
                                is_file: true,
                                len: 5,
                                modified: Some(UNIX_EPOCH + Duration::from_secs(10)),
                            }),
                        },
                        FileDirectoryEntry {
                            name: "alpha".into(),
                            is_symlink: false,
                            metadata: Some(FileMetadata {
                                is_dir: true,
                                is_file: false,
                                len: 0,
                                modified: None,
                            }),
                        },
                    ],
                ),
        )
        .send_now(ListDir { path: None })
        .unwrap();

        assert_eq!(got.path, canonical);
        assert_eq!(got.parent.as_deref(), Some("/real/home"));
        let names: Vec<_> = got
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, ["alpha", "link", "Apple.txt", "beta.md"]);
        assert_eq!(got.entries[0].kind, FsEntryKind::Dir);
        assert_eq!(got.entries[1].kind, FsEntryKind::SymlinkDir);
        assert_eq!(got.entries[2].kind, FsEntryKind::File);
        assert_eq!(got.entries[3].size, Some(7));
        assert_eq!(got.entries[3].modified, Some(12));
    }

    #[test]
    fn rejects_relative_paths() {
        let err = handler(FakeFileSystem::default())
            .send_now(ListDir {
                path: Some("alpha".into()),
            })
            .unwrap_err();

        assert_eq!(
            err,
            ListDirError::PathMustBeAbsolute {
                path: "alpha".into()
            }
        );
    }

    #[test]
    fn rejects_empty_paths() {
        let err = handler(FakeFileSystem::default())
            .send_now(ListDir {
                path: Some(String::new()),
            })
            .unwrap_err();

        assert_eq!(
            err,
            ListDirError::PathMustBeAbsolute {
                path: String::new()
            }
        );
    }

    #[test]
    fn classifies_broken_symlinks_as_other() {
        let home = "/home/u";
        let canonical = "/real/home/u";
        let got = handler(
            FakeFileSystem::default()
                .with_home(home)
                .with_canonical(home, canonical)
                .with_metadata(
                    canonical,
                    FileMetadata {
                        is_dir: true,
                        is_file: false,
                        len: 0,
                        modified: None,
                    },
                )
                .with_dir_entries(
                    canonical,
                    vec![FileDirectoryEntry {
                        name: "dangling".into(),
                        is_symlink: true,
                        metadata: None,
                    }],
                ),
        )
        .send_now(ListDir {
            path: Some(home.into()),
        })
        .unwrap();

        assert_eq!(got.entries[0].kind, FsEntryKind::Other);
        assert_eq!(got.entries[0].size, None);
    }
}
