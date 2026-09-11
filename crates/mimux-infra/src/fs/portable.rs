use std::{
    fs::File,
    io::{self, Read as _, Seek as _, SeekFrom, Write as _},
    path::{Path, PathBuf},
};

use mimux_application::ports::{
    FileUploadStore, FileUploadStoreError, FileUploadStoreErrorKind,
    file_system::{
        BoundedFileDirectoryEntries, FileDirectoryEntry, FileMetadata, FileSystem, FileSystemError,
        FileSystemErrorKind, OpenedPath,
    },
};

#[derive(Debug, Clone, Copy, Default)]
pub struct LocalFileSystem;

impl FileSystem for LocalFileSystem {
    fn home_dir(&self) -> Option<PathBuf> {
        dirs::home_dir()
    }

    fn metadata(&self, path: &Path) -> Result<FileMetadata, FileSystemError> {
        path.metadata()
            .map(|metadata| file_metadata(&metadata))
            .map_err(|error| io_error(&error))
    }

    fn open(&self, path: &Path) -> Result<Box<dyn OpenedPath>, FileSystemError> {
        let path = path.canonicalize().map_err(|error| io_error(&error))?;
        let metadata = path
            .metadata()
            .map(|metadata| file_metadata(&metadata))
            .map_err(|error| io_error(&error))?;
        let file = if metadata.is_file {
            Some(File::open(&path).map_err(|error| io_error(&error))?)
        } else {
            None
        };
        Ok(Box::new(LocalOpenedPath {
            file,
            path,
            metadata,
        }))
    }
}

impl FileUploadStore for LocalFileSystem {
    fn prepare_project_directory(
        &self,
        project: &mimux_models::ProjectPath,
        destination: &mimux_models::project::upload_directory::ProjectUploadDirectory,
    ) -> Result<PathBuf, FileUploadStoreError> {
        super::project_upload::prepare_directory(project, destination)
    }

    fn write_file_unique_atomic(
        &self,
        directory: &Path,
        file_name: &mimux_models::UploadFileName,
        bytes: &[u8],
    ) -> Result<PathBuf, FileUploadStoreError> {
        super::project_upload::write_unique(directory, file_name, bytes)
    }

    fn write_file_new_atomic(
        &self,
        directory: &Path,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<PathBuf, FileUploadStoreError> {
        let metadata = std::fs::metadata(directory)
            .map_err(|error| upload_store_io_error(directory, &error))?;
        if !metadata.is_dir() {
            return Err(FileUploadStoreError::new(
                FileUploadStoreErrorKind::NotDirectory,
                directory,
                "upload destination is not a directory",
            ));
        }

        let target = directory.join(file_name);
        match std::fs::symlink_metadata(&target) {
            Ok(_) => {
                return Err(FileUploadStoreError::new(
                    FileUploadStoreErrorKind::AlreadyExists,
                    &target,
                    "upload destination already exists",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(upload_store_io_error(&target, &error)),
        }

        let mut temporary = tempfile::Builder::new()
            .prefix(".mimux-upload-")
            .tempfile_in(directory)
            .map_err(|error| upload_store_io_error(directory, &error))?;
        temporary
            .write_all(bytes)
            .map_err(|error| upload_store_io_error(&target, &error))?;
        temporary
            .persist_noclobber(&target)
            .map_err(|error| upload_store_io_error(&target, &error.error))?;
        Ok(target)
    }
}

struct LocalOpenedPath {
    file: Option<File>,
    path: PathBuf,
    metadata: FileMetadata,
}

impl OpenedPath for LocalOpenedPath {
    fn path(&self) -> &Path {
        &self.path
    }

    fn metadata(&self) -> &FileMetadata {
        &self.metadata
    }

    fn read_dir(&self) -> Result<Vec<FileDirectoryEntry>, FileSystemError> {
        Ok(self.read_dir_bounded(usize::MAX)?.entries)
    }

    fn read_dir_bounded(
        &self,
        entries_max: usize,
    ) -> Result<BoundedFileDirectoryEntries, FileSystemError> {
        if !self.metadata.is_dir {
            return Err(FileSystemError::new(
                FileSystemErrorKind::Unexpected,
                "opened path is not a directory",
            ));
        }
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(&self.path).map_err(|error| io_error(&error))? {
            let entry = entry.map_err(|error| io_error(&error))?;
            let file_type = entry.file_type().map_err(|error| io_error(&error))?;
            entries.push(FileDirectoryEntry {
                name: entry.file_name().to_string_lossy().into_owned(),
                is_symlink: file_type.is_symlink(),
                metadata: entry
                    .metadata()
                    .ok()
                    .map(|metadata| file_metadata(&metadata)),
            });
            if entries.len() > entries_max {
                entries.truncate(entries_max);
                return Ok(BoundedFileDirectoryEntries {
                    entries,
                    has_more: true,
                });
            }
        }
        Ok(BoundedFileDirectoryEntries {
            entries,
            has_more: false,
        })
    }

    fn read(&mut self) -> Result<Vec<u8>, FileSystemError> {
        let mut readable = self.readable_clone()?;
        let mut bytes = Vec::new();
        readable
            .read_to_end(&mut bytes)
            .map_err(|error| io_error(&error))?;
        Ok(bytes)
    }

    fn read_bounded(&mut self, bytes_max: u64) -> Result<Vec<u8>, FileSystemError> {
        let mut readable = self.readable_clone()?;
        let mut bytes = Vec::new();
        (&mut readable)
            .take(bytes_max.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|error| io_error(&error))?;
        Ok(bytes)
    }
}

impl LocalOpenedPath {
    fn readable_clone(&self) -> Result<File, FileSystemError> {
        let mut file = self
            .file
            .as_ref()
            .ok_or_else(|| {
                FileSystemError::new(
                    FileSystemErrorKind::Unexpected,
                    "opened path is not a regular file",
                )
            })?
            .try_clone()
            .map_err(|error| io_error(&error))?;
        file.seek(SeekFrom::Start(0))
            .map_err(|error| io_error(&error))?;
        Ok(file)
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

fn upload_store_io_error(path: &Path, error: &io::Error) -> FileUploadStoreError {
    let kind = match error.kind() {
        io::ErrorKind::NotFound => FileUploadStoreErrorKind::NotFound,
        io::ErrorKind::NotADirectory => FileUploadStoreErrorKind::NotDirectory,
        io::ErrorKind::PermissionDenied => FileUploadStoreErrorKind::PermissionDenied,
        io::ErrorKind::AlreadyExists => FileUploadStoreErrorKind::AlreadyExists,
        _ => FileUploadStoreErrorKind::Unexpected,
    };
    FileUploadStoreError::new(kind, path, error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opened_file_is_bounded_and_rewinds() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("notes.txt");
        std::fs::write(&path, "inside").unwrap();
        let mut opened = LocalFileSystem.open(&path).unwrap();

        assert_eq!(opened.read_bounded(3).unwrap(), b"insi");
        assert_eq!(opened.read().unwrap(), b"inside");
    }

    #[test]
    fn directory_entries_report_files() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("notes.txt"), "inside").unwrap();
        let opened = LocalFileSystem.open(directory.path()).unwrap();

        let entries = opened.read_dir().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "notes.txt");
        assert!(entries[0].metadata.as_ref().unwrap().is_file);
    }
}
