use std::{io, path::Path};

use application::ports::{
    FileDirectoryEntry, FileMetadata, FileSystem, FileSystemError, FileSystemErrorKind,
};

#[derive(Debug, Clone, Copy, Default)]
pub struct LocalFileSystem;

impl FileSystem for LocalFileSystem {
    fn home_dir(&self) -> Option<std::path::PathBuf> {
        dirs::home_dir()
    }

    fn canonicalize(&self, path: &Path) -> Result<std::path::PathBuf, FileSystemError> {
        path.canonicalize().map_err(|error| io_error(&error))
    }

    fn metadata(&self, path: &Path) -> Result<FileMetadata, FileSystemError> {
        path.metadata()
            .map(|metadata| file_metadata(&metadata))
            .map_err(|error| io_error(&error))
    }

    fn read_dir(&self, path: &Path) -> Result<Vec<FileDirectoryEntry>, FileSystemError> {
        let entries = std::fs::read_dir(path).map_err(|error| io_error(&error))?;
        Ok(entries
            .filter_map(std::result::Result::ok)
            .filter_map(|entry| read_entry(&entry))
            .collect())
    }

    fn read(&self, path: &Path) -> Result<Vec<u8>, FileSystemError> {
        std::fs::read(path).map_err(|error| io_error(&error))
    }
}

fn read_entry(entry: &std::fs::DirEntry) -> Option<FileDirectoryEntry> {
    let name = entry.file_name().to_string_lossy().into_owned();
    let file_type = entry.file_type().ok()?;
    let metadata = std::fs::metadata(entry.path())
        .ok()
        .map(|metadata| file_metadata(&metadata));
    Some(FileDirectoryEntry {
        name,
        is_symlink: file_type.is_symlink(),
        metadata,
    })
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
