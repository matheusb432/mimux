use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

pub trait FileSystem: Send + Sync + 'static {
    fn home_dir(&self) -> Option<PathBuf>;
    fn metadata(&self, path: &Path) -> Result<FileMetadata, FileSystemError>;
    #[doc(hidden)]
    fn open(&self, _path: &Path) -> Result<Box<dyn OpenedPath>, FileSystemError> {
        Err(FileSystemError::new(
            FileSystemErrorKind::Unexpected,
            "pinned path opening is not supported",
        ))
    }
}

#[doc(hidden)]
pub trait OpenedPath: Send {
    fn path(&self) -> &Path;
    fn metadata(&self) -> &FileMetadata;
    fn read_dir(&self) -> Result<Vec<FileDirectoryEntry>, FileSystemError>;
    fn read_dir_bounded(
        &self,
        entries_max: usize,
    ) -> Result<BoundedFileDirectoryEntries, FileSystemError> {
        let mut entries = self.read_dir()?;
        let has_more = entries.len() > entries_max;
        entries.truncate(entries_max);
        Ok(BoundedFileDirectoryEntries { entries, has_more })
    }
    fn read(&mut self) -> Result<Vec<u8>, FileSystemError>;
    fn read_bounded(&mut self, _bytes_max: u64) -> Result<Vec<u8>, FileSystemError> {
        Err(FileSystemError::new(
            FileSystemErrorKind::Unexpected,
            "bounded reading is not supported",
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundedFileDirectoryEntries {
    pub entries: Vec<FileDirectoryEntry>,
    pub has_more: bool,
}

impl<T: FileSystem + ?Sized> FileSystem for std::sync::Arc<T> {
    fn home_dir(&self) -> Option<PathBuf> {
        (**self).home_dir()
    }

    fn metadata(&self, path: &Path) -> Result<FileMetadata, FileSystemError> {
        (**self).metadata(path)
    }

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
