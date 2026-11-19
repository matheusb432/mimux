use anyhow::Context;
use mimux_models::{ProfileId, ProjectId};
use thiserror::Error;

use crate::{
    database,
    profiles::{profile_project_limit_reached_after_addition, profile_terminal_tab_limit_reached},
};

#[derive(Debug)]
pub struct AddProfileProjects {
    pub profile_id: ProfileId,
    pub project_ids: Vec<ProjectId>,
}

#[derive(Debug, Error)]
pub enum AddProfileProjectsError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileId),
    #[error("profile project limit reached")]
    ProjectLimitReached,
    #[error("profile terminal tab limit reached")]
    TerminalTabLimitReached,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Appends the given projects to the profile, skipping ones it already has.
#[cqrsy::command]
pub async fn execute(
    command: AddProfileProjects,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), AddProfileProjectsError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting profile projects append transaction")?;
    let profile_id = *command.profile_id.as_ref();
    let profile_exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM profile WHERE profile_id = ?1) AS `exists!: bool`",
        profile_id,
    )
    .fetch_one(&mut *transaction)
    .await
    .context("checking profile for project append")?;
    if !profile_exists {
        return Err(AddProfileProjectsError::ProfileNotFound(command.profile_id));
    }

    let mut project_added = false;
    for project_id in &command.project_ids {
        let result = sqlx::query!(
            r#"
            INSERT INTO profile_project (profile_id, project_id, position)
            SELECT ?1, ?2, (
                SELECT COALESCE(MAX(position), -1) + 1
                FROM profile_project
                WHERE profile_id = ?1
            )
            FROM project
            WHERE project_id = ?2
              AND paused_at IS NULL AND unmanaged_at IS NULL
            ON CONFLICT (profile_id, project_id) DO NOTHING
            "#,
            profile_id,
            project_id.as_ref(),
        )
        .execute(&mut *transaction)
        .await
        .context("appending project to profile")?;
        project_added |= result.rows_affected() > 0;
    }
    let profile_project_count = sqlx::query_scalar!(
        "SELECT COUNT(*) FROM profile_project WHERE profile_id = ?1",
        profile_id,
    )
    .fetch_one(&mut *transaction)
    .await
    .context("counting profile projects after append")?;
    if profile_project_limit_reached_after_addition(project_added, profile_project_count) {
        return Err(AddProfileProjectsError::ProjectLimitReached);
    }
    if profile_terminal_tab_limit_reached(&mut transaction, profile_id).await? {
        return Err(AddProfileProjectsError::TerminalTabLimitReached);
    }

    transaction
        .commit()
        .await
        .context("committing profile projects append transaction")?;
    Ok(())
}
