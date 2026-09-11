use anyhow::Context;
use mimux_models::ProjectId;
use thiserror::Error;

use crate::{database, profiles::compact_project_positions_after};

#[derive(Debug)]
pub struct DisableProject {
    pub project_id: ProjectId,
}

#[derive(Debug, Error)]
pub enum DisableProjectError {
    #[error("project not found: {project_id}")]
    NotFound { project_id: ProjectId },
    #[error("project is already disabled: {project_id}")]
    AlreadyDisabled { project_id: ProjectId },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Disables a project while retaining unordered profile memberships.
#[cqrsy::command]
pub async fn execute(
    command: DisableProject,
    connection: &mut sqlx::SqliteConnection,
    catalog: &super::ProjectCatalogCache,
) -> Result<(), DisableProjectError> {
    let _catalog = catalog.invalidate().await;
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting project disable transaction")?;
    let state = sqlx::query!(
        "SELECT disabled_at AS \"disabled_at?\" FROM project WHERE project_id = ?1",
        command.project_id.as_ref(),
    )
    .fetch_optional(&mut *transaction)
    .await
    .context("resolving project to disable")?
    .ok_or_else(|| DisableProjectError::NotFound {
        project_id: command.project_id.clone(),
    })?;
    if state.disabled_at.is_some() {
        return Err(DisableProjectError::AlreadyDisabled {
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
    .context("reading project memberships before disable")?;
    sqlx::query!(
        r#"
        UPDATE project
        SET disabled_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
        WHERE project_id = ?1
        "#,
        command.project_id.as_ref(),
    )
    .execute(&mut *transaction)
    .await
    .context("disabling project")?;
    sqlx::query!(
        "UPDATE profile_project SET position = NULL WHERE project_id = ?1",
        command.project_id.as_ref(),
    )
    .execute(&mut *transaction)
    .await
    .context("clearing disabled project membership positions")?;
    sqlx::query("DELETE FROM profile_terminal_tab WHERE project_id = ?1")
        .bind(command.project_id.as_ref())
        .execute(&mut *transaction)
        .await
        .context("closing terminal tabs for disabled project")?;

    for membership in memberships {
        if let Some(position) = membership.position {
            compact_project_positions_after(&mut transaction, membership.profile_id, position)
                .await?;
        }
    }

    transaction
        .commit()
        .await
        .context("committing project disable transaction")?;
    Ok(())
}
