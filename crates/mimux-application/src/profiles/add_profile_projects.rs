use anyhow::Context;
use mimux_models::{ProfileName, ProjectId};
use thiserror::Error;

use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct AddProfileProjects {
    pub profile_name: ProfileName,
    pub project_ids: Vec<ProjectId>,
}

#[derive(Debug, Error)]
pub enum AddProfileProjectsError {
    #[error("no profile named \"{0}\"")]
    ProfileNotFound(ProfileName),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Appends the given projects to the named profile, skipping ones it already has.
#[cqrsy::command]
pub async fn execute(
    command: AddProfileProjects,
    database: &impl AppDbStore,
) -> Result<(), AddProfileProjectsError> {
    let mut transaction = database
        .begin_write()
        .await
        .context("starting profile projects append transaction")?;
    let profile_id = sqlx::query_scalar!(
        r#"
        SELECT profile_id
        FROM profile
        WHERE name = ?1
        "#,
        command.profile_name.as_str(),
    )
    .fetch_optional(&mut *transaction)
    .await
    .context("resolving profile for project append")?
    .ok_or_else(|| AddProfileProjectsError::ProfileNotFound(command.profile_name.clone()))?;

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
