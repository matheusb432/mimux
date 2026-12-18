use anyhow::Context;
use mimux_models::{
    Profile, ProfileId, ProfileName, ProjectId, profiles::appearance::ProfileAppearance,
};
use sqlx::Acquire as _;
use thiserror::Error;

#[derive(Debug)]
pub struct GetProfile {
    pub profile_id: ProfileId,
}

#[derive(Debug, Error)]
pub enum GetProfileError {
    #[error("profile not found: {0}")]
    NotFound(ProfileId),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Returns one profile by its stable identity.
#[cqrsy::query]
pub async fn execute(
    query: GetProfile,
    connection: &mut sqlx::SqliteConnection,
) -> Result<Profile, GetProfileError> {
    let mut transaction = connection
        .begin()
        .await
        .context("starting profile read transaction")?;
    let profile = load_profile(&mut transaction, query.profile_id)
        .await?
        .ok_or(GetProfileError::NotFound(query.profile_id))?;
    transaction
        .commit()
        .await
        .context("committing profile read transaction")?;
    Ok(profile)
}

pub(super) async fn load_profile(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    profile_id: ProfileId,
) -> anyhow::Result<Option<Profile>> {
    let Some(row) = sqlx::query!(
        r#"
        SELECT
            name AS "profile_name!",
            file_filter AS "file_filter!",
            appearance_icon, appearance_color, terminal_layout_id, shared_id
        FROM profile
        WHERE profile_id = ?1
        "#,
        profile_id.as_ref(),
    )
    .fetch_optional(&mut **transaction)
    .await
    .context("reading profile")?
    else {
        return Ok(None);
    };
    let memberships = sqlx::query_scalar!(
        r#"
        SELECT project.project_id AS "project_id?"
        FROM profile_project
        LEFT JOIN project
          ON project.project_id = profile_project.project_id
         AND profile_project.position IS NOT NULL
         AND project.paused_at IS NULL AND project.unmanaged_at IS NULL
        WHERE profile_project.profile_id = ?1
        ORDER BY profile_project.position
        "#,
        profile_id.as_ref(),
    )
    .fetch_all(&mut **transaction)
    .await
    .context("reading ordered profile memberships")?;
    let project_count = memberships.len();
    let project_ids = memberships
        .into_iter()
        .flatten()
        .map(ProjectId::try_new)
        .collect::<Result<Vec<_>, _>>()
        .context("validating stored profile project identities")?;
    let profile_name =
        ProfileName::try_new(row.profile_name).context("validating stored profile name")?;
    let file_filter = row
        .file_filter
        .parse()
        .context("validating stored profile file filter")?;
    let appearance = ProfileAppearance::try_new(&row.appearance_icon, &row.appearance_color)
        .context("validating stored profile appearance")?;
    let shared_id = row
        .shared_id
        .map(mimux_models::workspace::ProfileSharedId::try_new)
        .transpose()
        .context("validating stored profile shared ID")?;
    let terminal_layout = row
        .terminal_layout_id
        .map(mimux_models::terminal_layout::TerminalLayoutId::try_new)
        .transpose()
        .context("validating stored profile terminal layout")?;
    Profile::try_new(
        profile_id,
        profile_name,
        project_ids,
        file_filter,
        appearance,
    )
    .and_then(|profile| profile.try_with_project_count(project_count))
    .context("validating stored profile")
    .map(|profile| {
        profile
            .with_terminal_layout(terminal_layout)
            .with_shared_id(shared_id)
    })
    .map(Some)
}
