use std::path::PathBuf;

use anyhow::Context as _;
use mimux_models::{ProjectId, UploadDirectoryPath, UploadFileBytes, UploadFileName};

use super::upload_file;
use crate::{ports::FileUploadStore, projects::get_project};

#[derive(Debug)]
pub struct UploadProjectFile {
    pub project_id: ProjectId,
    pub directory: UploadDirectoryPath,
    pub file_name: UploadFileName,
    pub file_bytes: UploadFileBytes,
}

#[derive(Debug, thiserror::Error)]
pub enum UploadProjectFileError {
    #[error(transparent)]
    Project(#[from] get_project::GetProjectError),
    #[error("project is disabled")]
    ProjectDisabled,
    #[error("the upload destination changed; select the file again")]
    DestinationChanged,
    #[error(transparent)]
    Upload(#[from] upload_file::Error),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::command]
pub async fn execute(
    command: UploadProjectFile,
    database: &sqlx::SqlitePool,
    store: &impl FileUploadStore,
) -> Result<PathBuf, UploadProjectFileError> {
    let mut connection = database.acquire().await.context("reading upload project")?;
    let project = get_project::execute(
        get_project::GetProject {
            project_id: command.project_id,
        },
        &mut connection,
    )
    .await?;
    drop(connection);
    if !project.is_enabled() {
        return Err(UploadProjectFileError::ProjectDisabled);
    }
    if project.upload_directory().resolve(project.path()) != command.directory.as_path() {
        return Err(UploadProjectFileError::DestinationChanged);
    }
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
