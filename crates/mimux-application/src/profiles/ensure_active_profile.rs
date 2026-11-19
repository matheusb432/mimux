use anyhow::Context as _;
use mimux_models::{PROFILE_PROJECTS_MAX, ProfileId};

use crate::database;

#[derive(Debug)]
pub struct EnsureActiveProfile;

/// Initializes the workspace once, preserving any existing active profile.
#[cqrsy::command]
pub async fn execute(
    _command: EnsureActiveProfile,
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<ProfileId> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting workspace initialization")?;
    let active = sqlx::query_scalar!(
        "SELECT active_profile_id FROM profile_state WHERE profile_state_id = 1"
    )
    .fetch_one(&mut *transaction)
    .await
    .context("reading active workspace")?;
    let selected = if let Some(id) = active {
        id
    } else if let Some(id) =
        sqlx::query_scalar!("SELECT profile_id FROM profile ORDER BY position LIMIT 1")
            .fetch_optional(&mut *transaction)
            .await
            .context("finding initial workspace")?
    {
        id
    } else {
        let id = sqlx::query_scalar!("INSERT INTO profile (name, position, file_filter) VALUES ('Default', 0, 'all_files') RETURNING profile_id AS `profile_id!: i64`")
            .fetch_all(&mut *transaction).await.context("creating default workspace")?
            .pop().context("created default workspace row is missing")?;
        let capacity =
            i64::try_from(PROFILE_PROJECTS_MAX).context("converting the profile project limit")?;
        // Before profiles were used, every active project was available from home.
        // Preserve that entry point up to the profile's existing capacity.
        sqlx::query!(
            "INSERT INTO profile_project (profile_id, project_id, position)
            SELECT ?1, project_id, ROW_NUMBER() OVER (ORDER BY display_name) - 1
            FROM project WHERE paused_at IS NULL AND unmanaged_at IS NULL ORDER BY display_name LIMIT ?2",
            id,
            capacity
        )
        .execute(&mut *transaction)
        .await
        .context("including existing projects in default workspace")?;
        id
    };
    let profile_id = ProfileId::try_new(selected).context("validating initialized profile")?;
    if active != Some(selected) {
        sqlx::query!(
            "UPDATE profile_state SET active_profile_id = ?1 WHERE profile_state_id = 1",
            selected
        )
        .execute(&mut *transaction)
        .await
        .context("activating initial workspace")?;
    }
    transaction
        .commit()
        .await
        .context("committing workspace initialization")?;
    Ok(profile_id)
}
