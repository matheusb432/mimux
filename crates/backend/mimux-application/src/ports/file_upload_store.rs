use std::path::{Path, PathBuf};

pub trait FileUploadStore: Send + Sync + 'static {
    fn write_file_new_atomic(
        &self,
        directory: &Path,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<PathBuf, FileUploadStoreError>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileUploadStoreErrorKind {
    NotFound,
    NotDirectory,
    PermissionDenied,
    AlreadyExists,
    Unexpected,
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct FileUploadStoreError {
    pub kind: FileUploadStoreErrorKind,
    pub path: PathBuf,
    pub message: String,
}

impl FileUploadStoreError {
    #[must_use]
    pub fn new(
        kind: FileUploadStoreErrorKind,
        path: impl Into<PathBuf>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            path: path.into(),
            message: message.into(),
        }
    }
}
