use anyhow::Context;
use mimux_models::ProjectId;
use thiserror::Error;

use crate::database;

#[derive(Debug)]
pub struct EnableProject {
    pub project_id: ProjectId,
}

#[derive(Debug, Error)]
pub enum EnableProjectError {
    #[error("project not found: {project_id}")]
    NotFound { project_id: ProjectId },
    #[error("project is already enabled: {project_id}")]
    AlreadyEnabled { project_id: ProjectId },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Enables a project and appends each retained profile membership.
#[cqrsy::command]
pub async fn execute(
    command: EnableProject,
    connection: &mut sqlx::SqliteConnection,
    catalog: &super::ProjectCatalogCache,
) -> Result<(), EnableProjectError> {
    let _catalog = catalog.invalidate().await;
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting project enable transaction")?;
    let state = sqlx::query!(
        "SELECT disabled_at AS \"disabled_at?\" FROM project WHERE project_id = ?1",
        command.project_id.as_ref(),
    )
    .fetch_optional(&mut *transaction)
    .await
    .context("resolving project to enable")?
    .ok_or_else(|| EnableProjectError::NotFound {
        project_id: command.project_id.clone(),
    })?;
    if state.disabled_at.is_none() {
        return Err(EnableProjectError::AlreadyEnabled {
            project_id: command.project_id,
        });
    }

    let profile_ids = sqlx::query_scalar!(
        "SELECT profile_id FROM profile_project WHERE project_id = ?1 ORDER BY profile_id",
        command.project_id.as_ref(),
    )
    .fetch_all(&mut *transaction)
    .await
    .context("reading retained project memberships")?;
    sqlx::query!(
        "UPDATE project SET disabled_at = NULL WHERE project_id = ?1",
        command.project_id.as_ref(),
    )
    .execute(&mut *transaction)
    .await
    .context("enabling project")?;

    for profile_id in profile_ids {
        sqlx::query!(
            r#"
            UPDATE profile_project
            SET position = (
                SELECT COALESCE(MAX(position), -1) + 1
                FROM profile_project AS ordered_project
                WHERE ordered_project.profile_id = ?1
            )
            WHERE profile_id = ?1
              AND project_id = ?2
              AND position IS NULL
            "#,
            profile_id,
            command.project_id.as_ref(),
        )
        .execute(&mut *transaction)
        .await
        .context("appending enabled project membership")?;
    }

    transaction
        .commit()
        .await
        .context("committing project enable transaction")?;
    Ok(())
}
