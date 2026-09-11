use anyhow::Context as _;
use mimux_models::{
    ProjectColor, ProjectFileIgnoreMode, ProjectId, ProjectMuxSessionName, ProjectName,
    ProjectPath, ProjectPushNotifications, ViewableFileExtensions,
    project::upload_directory::ProjectUploadDirectory,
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
    pub upload_directory: ProjectUploadDirectory,
    pub push_notifications: ProjectPushNotifications,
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
    catalog: &super::ProjectCatalogCache,
) -> Result<(), CreateProjectError> {
    let _catalog = catalog.invalidate().await;
    let mut transaction = crate::database::begin_write(connection)
        .await
        .context("starting project mutation transaction")?;
    let color = command.color.map(|color| color.to_string());
    let viewable_extensions = encode_viewable_extensions(&command.viewable_extensions)
        .context("preparing project viewable file extensions")?;
    let file_ignore_mode = command.file_ignore_mode.as_str();
    let upload_directory_kind = command.upload_directory.kind().as_str();
    let upload_directory = command.upload_directory.as_str();
    let push_notifications_enabled = Option::<bool>::from(command.push_notifications);
    let result = sqlx::query!(
        r#"
        INSERT INTO project (
            project_id,
            display_name,
            directory,
            mux_session_name,
            color,
            viewable_extensions,
            file_ignore_mode,
            upload_directory_kind,
            upload_directory,
            push_notifications_enabled
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
        "#,
        command.project_id.as_ref(),
        command.display_name.as_ref(),
        command.directory.to_string(),
        command.mux_session_name.as_ref(),
        color,
        viewable_extensions,
        file_ignore_mode,
        upload_directory_kind,
        upload_directory,
        push_notifications_enabled,
    )
    .execute(&mut *transaction)
    .await;

    match result {
        Ok(_) => {
            transaction
                .commit()
                .await
                .context("committing project creation")?;
            Ok(())
        }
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
