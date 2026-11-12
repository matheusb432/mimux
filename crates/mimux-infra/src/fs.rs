use std::{
    io,
    path::{Path, PathBuf},
};

use mimux_application::ports::{
    FileMetadata, FileSystemError, FileSystemErrorKind, FileUploadStore, FileUploadStoreError,
};

mod file_listing;
mod file_name_indexes;
#[cfg_attr(target_os = "linux", path = "fs/linux.rs")]
#[cfg_attr(not(target_os = "linux"), path = "fs/portable.rs")]
mod platform;
mod project_file_visibility;
mod project_upload;
mod upload_staging;

pub use file_name_indexes::CachedFileNameIndexes;
pub use platform::LocalFileSystem;
pub use project_file_visibility::GitIgnoreFileVisibility;
pub use upload_staging::UploadStagingDirectory;

impl FileUploadStore for LocalFileSystem {
    fn prepare_project_directory(
        &self,
        project: &mimux_models::ProjectPath,
        destination: &mimux_models::project::upload_directory::ProjectUploadDirectory,
    ) -> Result<PathBuf, FileUploadStoreError> {
        project_upload::prepare_directory(project, destination)
    }

    fn write_file_unique_atomic(
        &self,
        directory: &Path,
        file_name: &mimux_models::UploadFileName,
        bytes: &[u8],
    ) -> Result<PathBuf, FileUploadStoreError> {
        project_upload::write_unique(directory, file_name, bytes)
    }

    fn write_file_new_atomic(
        &self,
        directory: &Path,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<PathBuf, FileUploadStoreError> {
        project_upload::write_new(directory, file_name, bytes)
    }
}

fn file_metadata(metadata: &std::fs::Metadata) -> FileMetadata {
    FileMetadata {
        is_dir: metadata.is_dir(),
        is_file: metadata.is_file(),
        len: metadata.len(),
        modified: metadata.modified().ok(),
    }
}

fn io_error(error: &io::Error) -> FileSystemError {
    let kind = match error.kind() {
        io::ErrorKind::NotFound => FileSystemErrorKind::NotFound,
        io::ErrorKind::PermissionDenied => FileSystemErrorKind::PermissionDenied,
        _ => FileSystemErrorKind::Unexpected,
    };
    FileSystemError::new(kind, error.to_string())
}
