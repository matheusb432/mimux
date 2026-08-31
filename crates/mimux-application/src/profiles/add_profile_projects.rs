use anyhow::Context;
use mimux_models::{ProfileId, ProjectId};
use thiserror::Error;

use crate::database;

#[derive(Debug)]
pub struct AddProfileProjects {
    pub profile_id: ProfileId,
    pub project_ids: Vec<ProjectId>,
}

#[derive(Debug, Error)]
pub enum AddProfileProjectsError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileId),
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

    for project_id in &command.project_ids {
        sqlx::query!(
            r#"
            INSERT INTO profile_project (profile_id, project_id, position)
            SELECT ?1, ?2, (
                SELECT COALESCE(MAX(position), -1) + 1
                FROM profile_project
                WHERE profile_id = ?1
            )
            FROM project
            WHERE project_id = ?2
              AND disabled_at IS NULL
            ON CONFLICT (profile_id, project_id) DO NOTHING
            "#,
            profile_id,
            project_id.as_ref(),
        )
        .execute(&mut *transaction)
        .await
        .context("appending project to profile")?;
    }

    transaction
        .commit()
        .await
        .context("committing profile projects append transaction")?;
    Ok(())
}
