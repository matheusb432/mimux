use anyhow::Context;
use mimux_models::{
    Profile, ProfileId, ProfileName, ProjectId, profiles::appearance::ProfileAppearance,
};
use sqlx::Acquire as _;
use thiserror::Error;

#[derive(Debug)]
pub struct GetActiveProfile;

#[derive(Debug, Error)]
pub enum GetActiveProfileError {
    #[error("no active profile")]
    NoActiveProfile,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Returns the currently active profile.
#[cqrsy::query]
pub async fn execute(
    _query: GetActiveProfile,
    connection: &mut sqlx::SqliteConnection,
) -> Result<Profile, GetActiveProfileError> {
    let mut transaction = connection
        .begin()
        .await
        .context("starting active profile read transaction")?;
    let profile = load_active_profile(&mut transaction).await?;
    transaction
        .commit()
        .await
        .context("committing active profile read transaction")?;
    Ok(profile)
}

async fn load_active_profile(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
) -> Result<Profile, GetActiveProfileError> {
    let rows = sqlx::query!(
        r#"
        SELECT
            profile.profile_id AS "profile_id!",
            profile.name AS "profile_name!",
            profile.file_filter AS "file_filter!",
            profile.appearance_icon, profile.appearance_color,
            project.project_id AS "project_id?"
        FROM profile_state
        JOIN profile
          ON profile.profile_id = profile_state.active_profile_id
        LEFT JOIN profile_project
          ON profile_project.profile_id = profile.profile_id
         AND profile_project.position IS NOT NULL
         AND EXISTS (
             SELECT 1
             FROM project
             WHERE project.project_id = profile_project.project_id
               AND project.disabled_at IS NULL
         )
        LEFT JOIN project
          ON project.project_id = profile_project.project_id
         AND project.disabled_at IS NULL
        WHERE profile_state.profile_state_id = 1
        ORDER BY profile_project.position
        "#,
    )
    .fetch_all(&mut **transaction)
    .await
    .context("reading active profile")?;
    let first = rows.first().ok_or(GetActiveProfileError::NoActiveProfile)?;
    let profile_id = ProfileId::try_new(first.profile_id)
        .context("validating stored active profile identity")?;
    let profile_name = ProfileName::try_new(first.profile_name.clone())
        .context("validating stored active profile name")?;
    let file_filter = first
        .file_filter
        .parse()
        .context("validating stored active profile file filter")?;
    let appearance = ProfileAppearance::try_new(&first.appearance_icon, &first.appearance_color)
        .context("validating stored active profile appearance")?;
    let mut projects = Vec::new();

    for row in rows {
        let project = row
            .project_id
            .map(ProjectId::try_new)
            .transpose()
            .context("validating stored project identity")?;
        projects.extend(project);
    }

    Profile::try_new(profile_id, profile_name, projects, file_filter, appearance)
        .context("validating stored active profile")
        .map_err(Into::into)
}
