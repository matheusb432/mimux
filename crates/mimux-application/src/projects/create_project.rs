use mimux_models::{ProjectColor, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath};
use sqlx::error::ErrorKind;
use thiserror::Error;

use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct CreateProject {
    pub project_id: ProjectId,
    pub display_name: ProjectName,
    pub directory: ProjectPath,
    pub mux_session_name: ProjectMuxSessionName,
    pub color: Option<ProjectColor>,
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
    database: &impl AppDbStore,
) -> Result<(), CreateProjectError> {
    let color = command.color.map(|color| color.to_string());
    let result = sqlx::query!(
        r#"
        INSERT INTO project (
            project_id,
            display_name,
            directory,
            mux_session_name,
            color
        )
        VALUES (?1, ?2, ?3, ?4, ?5)
        "#,
        command.project_id.as_ref(),
        command.display_name.as_ref(),
        command.directory.to_string(),
        command.mux_session_name.as_ref(),
        color,
    )
    .execute(database.pool())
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
