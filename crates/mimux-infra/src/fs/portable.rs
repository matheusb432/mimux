use std::{
    fs::File,
    io::{Read as _, Seek as _, SeekFrom},
    path::{Path, PathBuf},
};

use mimux_application::ports::file_system::{
    BoundedFileDirectoryEntries, FileDirectoryEntry, FileMetadata, FileSystem, FileSystemError,
    FileSystemErrorKind, FileSystemProbe, OpenedPath,
};

use super::{file_metadata, io_error};

#[derive(Debug, Clone, Copy, Default)]
pub struct LocalFileSystem;

impl FileSystemProbe for LocalFileSystem {
    // `dirs` ignores USERPROFILE, which Windows child processes need.
    fn home_dir(&self) -> Option<PathBuf> {
        std::env::home_dir()
    }

    fn metadata(&self, path: &Path) -> Result<FileMetadata, FileSystemError> {
        path.metadata()
            .map(|metadata| file_metadata(&metadata))
            .map_err(|error| io_error(&error))
    }
}

impl FileSystem for LocalFileSystem {
    fn open(&self, path: &Path) -> Result<Box<dyn OpenedPath>, FileSystemError> {
        let path = dunce::canonicalize(path).map_err(|error| io_error(&error))?;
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
            // DirEntry caches stale NTFS directory timestamps and does not follow symlinks.
            let metadata = if file_type.is_symlink() || (cfg!(windows) && file_type.is_dir()) {
                std::fs::metadata(entry.path())
            } else {
                entry.metadata()
            };
            entries.push(FileDirectoryEntry {
                name: entry.file_name().to_string_lossy().into_owned(),
                is_symlink: file_type.is_symlink(),
                metadata: metadata.ok().map(|metadata| file_metadata(&metadata)),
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
