use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

/// Resolves the home directory and probes path metadata without opening contents.
pub trait FileSystemProbe: Send + Sync + 'static {
    fn home_dir(&self) -> Option<PathBuf>;
    fn metadata(&self, path: &Path) -> Result<FileMetadata, FileSystemError>;
}

/// Opens paths for pinned, bounded directory and file reads.
pub trait FileSystem: FileSystemProbe {
    fn open(&self, path: &Path) -> Result<Box<dyn OpenedPath>, FileSystemError>;
}

#[doc(hidden)]
pub trait OpenedPath: Send {
    fn path(&self) -> &Path;
    fn metadata(&self) -> &FileMetadata;
    fn read_dir(&self) -> Result<Vec<FileDirectoryEntry>, FileSystemError> {
        Ok(self.read_dir_bounded(usize::MAX)?.entries)
    }
    fn read_dir_bounded(
        &self,
        entries_max: usize,
    ) -> Result<BoundedFileDirectoryEntries, FileSystemError>;
    fn read(&mut self) -> Result<Vec<u8>, FileSystemError> {
        self.read_bounded(u64::MAX)
    }
    fn read_bounded(&mut self, bytes_max: u64) -> Result<Vec<u8>, FileSystemError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundedFileDirectoryEntries {
    pub entries: Vec<FileDirectoryEntry>,
    pub has_more: bool,
}

impl<T: FileSystemProbe + ?Sized> FileSystemProbe for std::sync::Arc<T> {
    fn home_dir(&self) -> Option<PathBuf> {
        (**self).home_dir()
    }

    fn metadata(&self, path: &Path) -> Result<FileMetadata, FileSystemError> {
        (**self).metadata(path)
    }
}

impl<T: FileSystem + ?Sized> FileSystem for std::sync::Arc<T> {
    fn open(&self, path: &Path) -> Result<Box<dyn OpenedPath>, FileSystemError> {
        (**self).open(path)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileSystemErrorKind {
    NotFound,
    PermissionDenied,
    Unexpected,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct FileSystemError {
    pub kind: FileSystemErrorKind,
    pub message: String,
}

impl FileSystemError {
    #[must_use]
    pub fn new(kind: FileSystemErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMetadata {
    pub is_dir: bool,
    pub is_file: bool,
    pub len: u64,
    pub modified: Option<SystemTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDirectoryEntry {
    pub name: String,
    pub is_symlink: bool,
    pub metadata: Option<FileMetadata>,
}
