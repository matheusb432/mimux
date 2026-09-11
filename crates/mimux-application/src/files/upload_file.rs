use std::path::PathBuf;

use mimux_models::{UploadDirectoryPath, UploadFileBytes, UploadFileName};

use crate::ports::{FileUploadStore, FileUploadStoreError, FileUploadStoreErrorKind};

#[derive(Debug)]
pub struct UploadFile {
    directory: UploadDirectoryPath,
    file_name: UploadFileName,
    file_bytes: UploadFileBytes,
}

impl UploadFile {
    #[must_use]
    pub fn new(
        directory: UploadDirectoryPath,
        file_name: UploadFileName,
        file_bytes: UploadFileBytes,
    ) -> Self {
        Self {
            directory,
            file_name,
            file_bytes,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UploadFileOk {
    pub path: PathBuf,
    pub size: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum Error {
    #[error("the destination does not exist: {path}")]
    NotFound { path: String },
    #[error("the destination is not a directory: {path}")]
    NotDirectory { path: String },
    #[error("the destination cannot be written: {path}")]
    PermissionDenied { path: String },
    #[error("the destination file already exists: {path}")]
    AlreadyExists { path: String },
    #[error("upload storage failed for {path}: {message}")]
    Unexpected { path: String, message: String },
}

#[cqrsy::command]
pub fn execute(command: UploadFile, store: &impl FileUploadStore) -> Result<UploadFileOk, Error> {
    let UploadFile {
        directory,
        file_name,
        file_bytes,
    } = command;
    let size = file_bytes.size_bytes_u64();
    let path = store
        .write_file_new_atomic(
            directory.as_path(),
            file_name.as_str(),
            file_bytes.as_slice(),
        )
        .map_err(store_error)?;

    Ok(UploadFileOk { path, size })
}

pub(super) fn store_error(error: FileUploadStoreError) -> Error {
    let path = error.path.to_string_lossy().into_owned();
    match error.kind {
        FileUploadStoreErrorKind::NotFound => Error::NotFound { path },
        FileUploadStoreErrorKind::NotDirectory => Error::NotDirectory { path },
        FileUploadStoreErrorKind::PermissionDenied => Error::PermissionDenied { path },
        FileUploadStoreErrorKind::AlreadyExists => Error::AlreadyExists { path },
        FileUploadStoreErrorKind::Unexpected => Error::Unexpected {
            path,
            message: error.message,
        },
    }
}
