use std::path::PathBuf;

use mimux_models::{ProjectId, UploadDirectoryPath, UploadFileBytes, UploadFileName};

use super::{upload_file, upload_sessions};
use crate::{ports::FileUploadStore, projects::get_project};

#[derive(Debug)]
pub struct UploadProjectFile {
    pub project_id: ProjectId,
    /// The destination the caller showed for confirmation; absent accepts the current one.
    pub confirmed_directory: Option<UploadDirectoryPath>,
    pub file_name: UploadFileName,
    pub file_bytes: UploadFileBytes,
}

#[derive(Debug, thiserror::Error)]
pub enum UploadProjectFileError {
    #[error(transparent)]
    Project(#[from] get_project::GetProjectError),
    #[error("project is paused")]
    ProjectPaused,
    #[error("the upload destination changed; select the file again")]
    DestinationChanged,
    #[error(transparent)]
    Upload(#[from] upload_file::Error),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Writes a file into an active project's current upload destination on this machine, creating
/// the destination and numbering a taken name.
#[cqrsy::command]
pub async fn execute(
    command: UploadProjectFile,
    database: &impl crate::ports::app_db::AppDb,
    store: &impl FileUploadStore,
) -> Result<PathBuf, UploadProjectFileError> {
    let project = upload_sessions::current_project(
        command.project_id,
        command.confirmed_directory.as_ref(),
        database,
    )
    .await?;
    let directory = store
        .prepare_project_directory(project.path(), project.upload_directory())
        .map_err(upload_file::store_error)?;
    store
        .write_file_unique_atomic(
            &directory,
            &command.file_name,
            command.file_bytes.as_slice(),
        )
        .map_err(upload_file::store_error)
        .map_err(Into::into)
}
