use anyhow::Context as _;
use mimux_models::{
    ProjectColor, ProjectFileIgnoreMode, ProjectId, ProjectMuxSessionName, ProjectName,
    ProjectPath, ViewableFileExtensions,
};
use sqlx::error::ErrorKind;
use thiserror::Error;

use super::encode_viewable_extensions;

#[derive(Debug)]
pub struct CreateProject {
    pub project_id: ProjectId,
    pub display_name: ProjectName,
    pub directory: ProjectPath,
    pub mux_session_name: ProjectMuxSessionName,
    pub color: Option<ProjectColor>,
    pub viewable_extensions: ViewableFileExtensions,
    pub file_ignore_mode: ProjectFileIgnoreMode,
}

#[derive(Debug, Error)]
pub enum CreateProjectError {
    #[error("project identity or metadata already exists")]
    AlreadyExists,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Creates an enabled project without mutating multiplexer state.
#[cqrsy::command]
pub async fn execute(
    command: CreateProject,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), CreateProjectError> {
    let color = command.color.map(|color| color.to_string());
    let viewable_extensions = encode_viewable_extensions(&command.viewable_extensions)
        .context("preparing project viewable file extensions")?;
    let file_ignore_mode = command.file_ignore_mode.as_str();
    let result = sqlx::query!(
        r#"
        INSERT INTO project (
            project_id,
            display_name,
            directory,
            mux_session_name,
            color,
            viewable_extensions,
            file_ignore_mode
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
        "#,
        command.project_id.as_ref(),
        command.display_name.as_ref(),
        command.directory.to_string(),
        command.mux_session_name.as_ref(),
        color,
        viewable_extensions,
        file_ignore_mode,
    )
    .execute(connection)
    .await;

    match result {
        Ok(_) => Ok(()),
        Err(error)
            if error.as_database_error().is_some_and(|database_error| {
                database_error.kind() == ErrorKind::UniqueViolation
            }) =>
        {
            Err(CreateProjectError::AlreadyExists)
        }
        Err(error) => Err(anyhow::Error::new(error).context("creating project").into()),
    }
}
