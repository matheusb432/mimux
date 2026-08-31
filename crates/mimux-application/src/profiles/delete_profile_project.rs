use anyhow::Context;
use mimux_models::{ProfileId, ProjectId};
use thiserror::Error;

use crate::{database, profiles::compact_project_positions_after};

#[derive(Debug)]
pub struct DeleteProfileProject {
    pub profile_id: ProfileId,
    pub project_id: ProjectId,
}

#[derive(Debug, Error)]
pub enum DeleteProfileProjectError {
    #[error("project not found: {profile_id}/{project_id}")]
    ProjectNotFound {
        profile_id: ProfileId,
        project_id: ProjectId,
    },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Deletes one profile project and compacts later project positions.
#[cqrsy::command]
pub async fn execute(
    command: DeleteProfileProject,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), DeleteProfileProjectError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting project delete transaction")?;
    let row = sqlx::query!(
        r#"
        SELECT
            profile_project.position AS "position?"
        FROM profile_project
        WHERE profile_project.profile_id = ?1
          AND profile_project.project_id = ?2
        "#,
        command.profile_id.as_ref(),
        command.project_id.as_ref(),
    )
    .fetch_optional(&mut *transaction)
    .await
    .context("resolving project to delete")?
    .ok_or_else(|| DeleteProfileProjectError::ProjectNotFound {
        profile_id: command.profile_id,
        project_id: command.project_id.clone(),
    })?;

    sqlx::query!(
        "DELETE FROM profile_project \
         WHERE profile_id = ?1 AND project_id = ?2",
        command.profile_id.as_ref(),
        command.project_id.as_ref(),
    )
    .execute(&mut *transaction)
    .await
    .context("deleting profile project")?;

    if let Some(position) = row.position {
        compact_project_positions_after(&mut transaction, *command.profile_id.as_ref(), position)
            .await?;
    }

    transaction
        .commit()
        .await
        .context("committing project delete transaction")?;
    Ok(())
}
