pub mod append_upload_chunk;
pub mod commit_upload_session;
pub mod create_upload_session;
pub mod delete_upload_session;
pub mod get_profile_file_scope;
pub mod get_upload_file_constraints;
pub mod get_upload_session;
pub mod list_directory;
pub mod open_file_preview;
pub mod read_file;
pub mod read_file_preview;
pub mod search_files;
pub mod upload_file;
pub mod upload_project_file;
pub mod upload_remote_project_file;
pub mod upload_sessions;

mod profile_file_scope;

#[cfg(test)]
mod test_support;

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
