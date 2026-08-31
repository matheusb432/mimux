use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use super::absolute_path;
use crate::ports::{
    FileDirectoryEntry, FileMetadata, FileSystem, FileSystemError, FileSystemErrorKind,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AbsoluteDirectoryPath(PathBuf);

impl AbsoluteDirectoryPath {
    pub fn try_new(path: impl Into<String>) -> Result<Self, AbsoluteDirectoryPathError> {
        let raw = path.into();
        absolute_path(&raw)
            .map(Self)
            .ok_or(AbsoluteDirectoryPathError { path: raw })
    }

    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

#[derive(Clone, Debug, thiserror::Error, Eq, PartialEq)]
#[error("directory path must be absolute: {path}")]
pub struct AbsoluteDirectoryPathError {
    pub path: String,
}

#[derive(Debug)]
pub enum ListDirectory {
    Home,
    AbsolutePath(AbsoluteDirectoryPath),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DirectoryEntryKind {
    Directory,
    File,
    SymlinkDirectory,
    SymlinkFile,
    Other,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectoryEntry {
    pub name: String,
    pub kind: DirectoryEntryKind,
    pub size: Option<u64>,
    pub modified: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectoryListing {
    pub path: PathBuf,
    pub parent: Option<PathBuf>,
    pub entries: Vec<DirectoryEntry>,
}

#[derive(Debug, thiserror::Error)]
pub enum ListDirectoryError {
    #[error("no home directory")]
    NoHomeDirectory,
    #[error("{message}")]
    NotFound { path: String, message: String },
    #[error("{message}")]
    PermissionDenied { path: String, message: String },
    #[error("{message}")]
    Unexpected { path: String, message: String },
    #[error("not a directory")]
    NotDirectory { path: String },
}

impl ListDirectoryError {
    #[must_use]
    pub fn path(&self) -> &str {
        match self {
            Self::NoHomeDirectory => "",
            Self::NotFound { path, .. }
            | Self::PermissionDenied { path, .. }
            | Self::Unexpected { path, .. }
            | Self::NotDirectory { path } => path,
        }
    }

    fn from_file_system(path: String, error: FileSystemError) -> Self {
        match error.kind {
            FileSystemErrorKind::NotFound => Self::NotFound {
                path,
                message: error.message,
            },
            FileSystemErrorKind::PermissionDenied => Self::PermissionDenied {
                path,
                message: error.message,
            },
            FileSystemErrorKind::Unexpected => Self::Unexpected {
                path,
                message: error.message,
            },
        }
    }
}

#[cqrsy::query]
pub fn execute(
    query: ListDirectory,
    file_system: &dyn FileSystem,
) -> Result<DirectoryListing, ListDirectoryError> {
    let requested = match query {
        ListDirectory::Home => file_system
            .home_dir()
            .ok_or(ListDirectoryError::NoHomeDirectory)?,
        ListDirectory::AbsolutePath(path) => path.0,
    };
    let raw = requested.to_string_lossy().into_owned();
    let opened = file_system
        .open(&requested)
        .map_err(|error| ListDirectoryError::from_file_system(raw.clone(), error))?;
    let canonical = opened.path().to_path_buf();
    if !opened.metadata().is_dir {
        return Err(ListDirectoryError::NotDirectory { path: raw });
    }

    let mut entries = opened
        .read_dir()
        .map_err(|error| ListDirectoryError::from_file_system(raw, error))?
        .into_iter()
        .map(directory_entry)
        .collect::<Vec<_>>();
    sort_entries(&mut entries);

    Ok(DirectoryListing {
        parent: canonical.parent().map(PathBuf::from),
        path: canonical,
        entries,
    })
}

fn directory_entry(entry: FileDirectoryEntry) -> DirectoryEntry {
    let kind = entry_kind(entry.is_symlink, entry.metadata.as_ref());
    let size = entry
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.is_file.then_some(metadata.len));
    let modified = entry
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.modified)
        .and_then(unix_seconds);

    DirectoryEntry {
        name: entry.name,
        kind,
        size,
        modified,
    }
}

fn entry_kind(is_symlink: bool, metadata: Option<&FileMetadata>) -> DirectoryEntryKind {
    let is_directory = metadata.is_some_and(|metadata| metadata.is_dir);
    let is_file = metadata.is_some_and(|metadata| metadata.is_file);
    match (is_symlink, is_directory, is_file) {
        (false, true, _) => DirectoryEntryKind::Directory,
        (false, _, true) => DirectoryEntryKind::File,
        (true, true, _) => DirectoryEntryKind::SymlinkDirectory,
        (true, _, true) => DirectoryEntryKind::SymlinkFile,
        _ => DirectoryEntryKind::Other,
    }
}

fn sort_entries(entries: &mut [DirectoryEntry]) {
    entries.sort_by_cached_key(|entry| {
        let is_directory = matches!(
            entry.kind,
            DirectoryEntryKind::Directory | DirectoryEntryKind::SymlinkDirectory
        );
        (!is_directory, entry.name.to_lowercase())
    });
}

fn unix_seconds(time: SystemTime) -> Option<u64> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs())
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    use std::time::{Duration, UNIX_EPOCH};

    use super::*;
    use crate::files::{list_directory, test_support::TempFileSystem};

    #[test]
    fn lists_home_and_sorts_directories_before_files() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(home.path().join("zeta")).unwrap();
        std::fs::create_dir(home.path().join("alpha")).unwrap();
        std::fs::write(home.path().join("Apple.txt"), "apple\n").unwrap();
        std::fs::write(home.path().join("beta.md"), "# beta\n").unwrap();
        let file_system = TempFileSystem::new(home.path());

        let listing = list_directory::execute(ListDirectory::Home, &file_system).unwrap();

        assert_eq!(listing.path, home.path().canonicalize().unwrap());
        assert_eq!(
            listing.parent,
            home.path()
                .canonicalize()
                .unwrap()
                .parent()
                .map(PathBuf::from)
        );
        assert_eq!(
            listing
                .entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["alpha", "zeta", "Apple.txt", "beta.md"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn canonicalizes_an_absolute_symlink_path() {
        let home = tempfile::tempdir().unwrap();
        let directory = home.path().join("directory");
        std::fs::create_dir(&directory).unwrap();
        let link = home.path().join("link");
        symlink(&directory, &link).unwrap();
        let file_system = TempFileSystem::new(home.path());

        let listing = list_directory::execute(
            ListDirectory::AbsolutePath(
                AbsoluteDirectoryPath::try_new(link.to_string_lossy()).unwrap(),
            ),
            &file_system,
        )
        .unwrap();

        assert_eq!(listing.path, directory.canonicalize().unwrap());
        assert_eq!(
            listing.parent,
            directory
                .canonicalize()
                .unwrap()
                .parent()
                .map(PathBuf::from)
        );
    }

    #[test]
    fn absolute_directory_path_rejects_relative_and_empty_values() {
        for path in ["alpha", ""] {
            assert_eq!(
                AbsoluteDirectoryPath::try_new(path),
                Err(AbsoluteDirectoryPathError {
                    path: path.to_string(),
                })
            );
        }
    }

    #[test]
    fn classifies_directory_rows_from_adapter_metadata() {
        let entry = FileDirectoryEntry {
            name: "link".into(),
            is_symlink: true,
            metadata: Some(FileMetadata {
                is_dir: true,
                is_file: false,
                len: 0,
                modified: Some(UNIX_EPOCH + Duration::from_secs(12)),
            }),
        };

        assert_eq!(
            directory_entry(entry),
            DirectoryEntry {
                name: "link".into(),
                kind: DirectoryEntryKind::SymlinkDirectory,
                size: None,
                modified: Some(12),
            }
        );
    }

    #[test]
    fn classifies_broken_symlinks_as_other() {
        assert_eq!(
            directory_entry(FileDirectoryEntry {
                name: "dangling".into(),
                is_symlink: true,
                metadata: None,
            }),
            DirectoryEntry {
                name: "dangling".into(),
                kind: DirectoryEntryKind::Other,
                size: None,
                modified: None,
            }
        );
    }
}
