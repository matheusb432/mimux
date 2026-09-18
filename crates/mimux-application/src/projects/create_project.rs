use anyhow::Context as _;
use mimux_models::{
    ProjectColor, ProjectFileIgnoreMode, ProjectId, ProjectMuxSessionName, ProjectName,
    ProjectPath, ProjectPushNotifications, ViewableFileExtensions,
    project::upload_directory::ProjectUploadDirectory,
};
use thiserror::Error;

use crate::{
    ports::app_db::{AppDb, AppDbTransaction},
    projects::project_store::{ProjectWriteError, ProjectWriteStore},
};

#[derive(Debug)]
pub struct CreateProject {
    pub project_id: ProjectId,
    pub display_name: ProjectName,
    pub directory: ProjectPath,
    pub mux_session_name: ProjectMuxSessionName,
    pub color: Option<ProjectColor>,
    pub viewable_extensions: ViewableFileExtensions,
    pub file_ignore_mode: ProjectFileIgnoreMode,
    pub upload_directory: ProjectUploadDirectory,
    pub terminal_layout: mimux_models::terminal_layout::ProjectTerminalLayout,
    pub push_notifications: ProjectPushNotifications,
}

#[derive(Debug, Error)]
pub enum CreateProjectError {
    #[error("project identity or metadata already exists")]
    AlreadyExists,
    #[error("selected terminal layout was not found")]
    TerminalLayoutNotFound,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Creates an enabled project without mutating multiplexer state.
#[cqrsy::command]
pub async fn execute(command: CreateProject, db: &impl AppDb) -> Result<(), CreateProjectError> {
    let mut tx = db
        .begin_write()
        .await
        .context("starting project creation")?;
    db.projects()
        .insert(&command, &mut tx)
        .await
        .map_err(|error| match error {
            ProjectWriteError::Conflict => CreateProjectError::AlreadyExists,
            ProjectWriteError::TerminalLayoutNotFound => CreateProjectError::TerminalLayoutNotFound,
            ProjectWriteError::Unexpected(error) => CreateProjectError::Unexpected(error),
        })?;
    tx.commit().await.context("committing project creation")?;
    Ok(())
}
