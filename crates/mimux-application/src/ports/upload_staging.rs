use std::path::{Path, PathBuf};

use mimux_models::{UploadFileName, files::upload_session::UploadSessionId};

use super::FileUploadStoreError;

/// Files that hold resumable uploads until they are committed into their destination.
pub trait UploadStaging: Send + Sync + 'static {
    /// Reserves an empty staged file under a new random ID.
    fn create_staged_upload(&self) -> Result<UploadSessionId, UploadStagingError>;

    /// Writes `bytes` at `offset_bytes`, replacing anything a failed earlier write left there.
    fn write_staged_upload(
        &self,
        id: &UploadSessionId,
        offset_bytes: u64,
        bytes: &[u8],
    ) -> Result<(), UploadStagingError>;

    /// Deletes the staged file; one already gone counts as deleted.
    fn remove_staged_upload(&self, id: &UploadSessionId) -> Result<(), UploadStagingError>;

    /// Moves the first `size_bytes` of the staged file, durably written, to `directory/file_name`
    /// without replacing an existing file.
    fn publish_staged_upload_new(
        &self,
        id: &UploadSessionId,
        size_bytes: u64,
        directory: &Path,
        file_name: &UploadFileName,
    ) -> Result<PathBuf, FileUploadStoreError>;

    /// Moves the first `size_bytes` of the staged file, durably written, into `directory`,
    /// numbering `file_name` when it is taken.
    fn publish_staged_upload_unique(
        &self,
        id: &UploadSessionId,
        size_bytes: u64,
        directory: &Path,
        file_name: &UploadFileName,
    ) -> Result<PathBuf, FileUploadStoreError>;
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("upload staging failed: {message}")]
pub struct UploadStagingError {
    pub message: String,
}

impl UploadStagingError {
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}
