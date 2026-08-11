use anyhow::Context;
use mimux_models::{ProfileName, ProjectId};
use thiserror::Error;

use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct DeleteProfileProject {
    pub profile_name: ProfileName,
    pub project_id: ProjectId,
}

#[derive(Debug, Error)]
pub enum DeleteProfileProjectError {
    #[error("project not found: {profile_name}/{project_id}")]
    ProjectNotFound {
        profile_name: ProfileName,
        project_id: ProjectId,
    },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Deletes one profile project and compacts later project positions.
#[cqrsy::command]
pub async fn execute(
    command: DeleteProfileProject,
    database: &impl AppDbStore,
) -> Result<(), DeleteProfileProjectError> {
    let mut transaction = database
        .begin_write()
        .await
        .context("starting project delete transaction")?;
    let row = sqlx::query!(
        r#"
        SELECT
            profile.profile_id AS "profile_id!",
            profile_project.position AS "position!"
        FROM profile
        JOIN profile_project
          ON profile_project.profile_id = profile.profile_id
        WHERE profile.name = ?1
          AND profile_project.project_id = ?2
        "#,
        command.profile_name.as_str(),
        command.project_id.as_ref(),
    )
    .fetch_optional(&mut *transaction)
    .await
    .context("resolving project to delete")?
    .ok_or_else(|| DeleteProfileProjectError::ProjectNotFound {
        profile_name: command.profile_name.clone(),
        project_id: command.project_id.clone(),
    })?;

    sqlx::query!(
        "DELETE FROM profile_project \
         WHERE profile_id = ?1 AND project_id = ?2",
        row.profile_id,
        command.project_id.as_ref(),
    )
    .execute(&mut *transaction)
    .await
    .context("deleting profile project")?;

    let row_count = sqlx::query_scalar!(
        "SELECT COUNT(*) FROM profile_project WHERE profile_id = ?1",
        row.profile_id,
    )
    .fetch_one(&mut *transaction)
    .await
    .context("counting projects after delete")?;
    let offset = row_count + 1;
    sqlx::query!(
        "UPDATE profile_project \
         SET position = position + ?1 \
         WHERE profile_id = ?2 AND position > ?3",
        offset,
        row.profile_id,
        row.position,
    )
    .execute(&mut *transaction)
    .await
    .context("moving later projects to temporary positions")?;
    sqlx::query!(
        "UPDATE profile_project \
         SET position = position - ?1 - 1 \
         WHERE profile_id = ?2 AND position >= ?3 + ?1 + 1",
        offset,
        row.profile_id,
        row.position,
    )
    .execute(&mut *transaction)
    .await
    .context("compacting later project positions")?;

    transaction
        .commit()
        .await
        .context("committing project delete transaction")?;
    Ok(())
}
