use std::path::{Path, PathBuf};

use mimux_models::files::FilePreviewPath;

use super::read_file::{self, ReadFile};
use crate::ports::FileSystem;

/// A preview is confined to the opened file's canonical directory.
#[derive(Clone, Debug)]
pub struct FilePreviewScope {
    directory: PathBuf,
    initial_path: FilePreviewPath,
}

impl FilePreviewScope {
    pub(super) fn directory(&self) -> &Path {
        &self.directory
    }

    #[must_use]
    pub const fn initial_path(&self) -> &FilePreviewPath {
        &self.initial_path
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Read(#[from] read_file::Error),
    #[error("the file path cannot be represented in a preview URL")]
    UnsupportedPath,
}

pub fn execute(query: ReadFile, file_system: &dyn FileSystem) -> Result<FilePreviewScope, Error> {
    let (raw, opened) = read_file::open(query, file_system)?;
    read_file::check_metadata(&raw, opened.as_ref(), read_file::MAX_READ_BYTES)?;
    let canonical = opened.path();
    let directory = canonical
        .parent()
        .ok_or(Error::UnsupportedPath)?
        .to_path_buf();
    let name = canonical
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or(Error::UnsupportedPath)?;
    let initial_path =
        FilePreviewPath::parse(name.to_owned()).map_err(|_| Error::UnsupportedPath)?;
    Ok(FilePreviewScope {
        directory,
        initial_path,
    })
}
