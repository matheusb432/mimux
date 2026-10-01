pub mod get_profile_file_scope;
pub mod get_upload_file_constraints;
pub mod list_directory;
pub mod open_file_preview;
pub mod read_file;
pub mod read_file_preview;
pub mod search_files;
pub mod upload_file;
pub mod upload_project_file;

mod profile_file_scope;

#[cfg(test)]
mod test_support;

use std::path::{Path, PathBuf};

use crate::ports::FileMetadata;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileEntryKind {
    Directory,
    File,
    SymlinkDirectory,
    SymlinkFile,
    Other,
}

impl FileEntryKind {
    fn from_metadata(is_symlink: bool, metadata: Option<&FileMetadata>) -> Self {
        let is_directory = metadata.is_some_and(|metadata| metadata.is_dir);
        let is_file = metadata.is_some_and(|metadata| metadata.is_file);
        match (is_symlink, is_directory, is_file) {
            (false, true, _) => Self::Directory,
            (false, _, true) => Self::File,
            (true, true, _) => Self::SymlinkDirectory,
            (true, _, true) => Self::SymlinkFile,
            _ => Self::Other,
        }
    }

    const fn is_directory(self) -> bool {
        matches!(self, Self::Directory | Self::SymlinkDirectory)
    }
}

fn absolute_path(raw: &str) -> Option<PathBuf> {
    (!raw.is_empty() && Path::new(raw).is_absolute()).then(|| PathBuf::from(raw))
}
