use anyhow::Context;
use mimux_models::{ProjectColor, ProjectIcon, ProjectId};
use thiserror::Error;

#[derive(Debug)]
pub struct SetProjectAppearance {
    pub project_id: ProjectId,
    pub icon: ProjectIcon,
    pub color_override: Option<ProjectColor>,
}

#[derive(Debug, Error)]
pub enum SetProjectAppearanceError {
    #[error("project does not exist: {project_id}")]
    ProjectNotFound { project_id: ProjectId },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Sets the canonical icon and color override for one project.
#[cqrsy::command]
pub async fn execute(
    command: SetProjectAppearance,
    connection: &mut sqlx::SqliteConnection,
    catalog: &super::ProjectCatalogCache,
) -> Result<(), SetProjectAppearanceError> {
    let _catalog = catalog.invalidate().await;
    let mut transaction = crate::database::begin_write(connection)
        .await
        .context("starting project mutation transaction")?;
    let color_override = command.color_override.map(|color| color.to_string());
    let result = sqlx::query!(
        r#"
        UPDATE project
        SET appearance_icon = ?2, appearance_color_override = ?3
        WHERE project_id = ?1
          AND disabled_at IS NULL
        "#,
        command.project_id.as_ref(),
        command.icon.as_str(),
        color_override,
    )
    .execute(&mut *transaction)
    .await
    .context("setting project appearance")?;
    if result.rows_affected() == 0 {
        return Err(SetProjectAppearanceError::ProjectNotFound {
            project_id: command.project_id,
        });
    }

    transaction
        .commit()
        .await
        .context("committing project appearance")?;
    Ok(())
}
