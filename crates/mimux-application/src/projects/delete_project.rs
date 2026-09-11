use anyhow::Context;
use mimux_models::ProjectId;
use thiserror::Error;

use crate::{database, profiles::compact_project_positions_after};

#[derive(Debug)]
pub struct DeleteProject {
    pub project_id: ProjectId,
}

#[derive(Debug, Error)]
pub enum DeleteProjectError {
    #[error("project not found: {project_id}")]
    NotFound { project_id: ProjectId },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Deletes a project and its memberships without mutating multiplexer state.
#[cqrsy::command]
pub async fn execute(
    command: DeleteProject,
    connection: &mut sqlx::SqliteConnection,
    catalog: &super::ProjectCatalogCache,
) -> Result<(), DeleteProjectError> {
    let _catalog = catalog.invalidate().await;
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting project delete transaction")?;
    let exists = sqlx::query_scalar!(
        "SELECT TRUE FROM project WHERE project_id = ?1",
        command.project_id.as_ref(),
    )
    .fetch_optional(&mut *transaction)
    .await
    .context("resolving project to delete")?
    .is_some();
    if !exists {
        return Err(DeleteProjectError::NotFound {
            project_id: command.project_id,
        });
    }

    let memberships = sqlx::query!(
        r#"
        SELECT profile_id AS "profile_id!", position AS "position?"
        FROM profile_project
        WHERE project_id = ?1
        "#,
        command.project_id.as_ref(),
    )
    .fetch_all(&mut *transaction)
    .await
    .context("reading project memberships before delete")?;
    sqlx::query!(
        "DELETE FROM project WHERE project_id = ?1",
        command.project_id.as_ref(),
    )
    .execute(&mut *transaction)
    .await
    .context("deleting project")?;

    for membership in memberships {
        if let Some(position) = membership.position {
            compact_project_positions_after(&mut transaction, membership.profile_id, position)
                .await?;
        }
    }

    transaction
        .commit()
        .await
        .context("committing project delete transaction")?;
    Ok(())
}
