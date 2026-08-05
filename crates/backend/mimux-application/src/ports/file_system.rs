use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

pub trait FileSystem: Send + Sync + 'static {
    fn home_dir(&self) -> Option<PathBuf>;
    fn canonicalize(&self, path: &Path) -> Result<PathBuf, FileSystemError>;
    fn metadata(&self, path: &Path) -> Result<FileMetadata, FileSystemError>;
    fn read_dir(&self, path: &Path) -> Result<Vec<FileDirectoryEntry>, FileSystemError>;
    fn read(&self, path: &Path) -> Result<Vec<u8>, FileSystemError>;
    #[doc(hidden)]
    fn open(&self, _path: &Path) -> Result<Box<dyn OpenedPath>, FileSystemError> {
        Err(FileSystemError::new(
            FileSystemErrorKind::Unexpected,
            "pinned path opening is not supported",
        ))
    }
    #[doc(hidden)]
    fn open_root(&self, _path: &Path) -> Result<Arc<dyn FileSystemRoot>, FileSystemRootError> {
        Err(FileSystemRootError::CapabilityUnavailable {
            message: "confined root opening is not supported".into(),
        })
    }
}

#[doc(hidden)]
pub trait FileSystemRoot: Send + Sync + 'static {
    fn path(&self) -> &Path;
    fn open(&self, relative_path: &Path) -> Result<Box<dyn OpenedPath>, FileSystemError>;
}

#[doc(hidden)]
pub trait OpenedPath: Send {
    fn path(&self) -> &Path;
    fn metadata(&self) -> &FileMetadata;
    fn read_dir(&self) -> Result<Vec<FileDirectoryEntry>, FileSystemError>;
    fn read(&mut self) -> Result<Vec<u8>, FileSystemError>;
    fn read_bounded(&mut self, _bytes_max: u64) -> Result<Vec<u8>, FileSystemError> {
        Err(FileSystemError::new(
            FileSystemErrorKind::Unexpected,
            "bounded reading is not supported",
        ))
    }
}

impl<T: FileSystem + ?Sized> FileSystem for std::sync::Arc<T> {
    fn home_dir(&self) -> Option<PathBuf> {
        (**self).home_dir()
    }

    fn canonicalize(&self, path: &Path) -> Result<PathBuf, FileSystemError> {
        (**self).canonicalize(path)
    }

    fn metadata(&self, path: &Path) -> Result<FileMetadata, FileSystemError> {
        (**self).metadata(path)
    }

    fn read_dir(&self, path: &Path) -> Result<Vec<FileDirectoryEntry>, FileSystemError> {
        (**self).read_dir(path)
    }

    fn read(&self, path: &Path) -> Result<Vec<u8>, FileSystemError> {
        (**self).read(path)
    }

    fn open(&self, path: &Path) -> Result<Box<dyn OpenedPath>, FileSystemError> {
        (**self).open(path)
    }

    fn open_root(&self, path: &Path) -> Result<Arc<dyn FileSystemRoot>, FileSystemRootError> {
        (**self).open_root(path)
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

#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FileSystemRootError {
    #[error(transparent)]
    Unusable(#[from] FileSystemError),
    #[error("file access capability is unavailable: {message}")]
    CapabilityUnavailable { message: String },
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
