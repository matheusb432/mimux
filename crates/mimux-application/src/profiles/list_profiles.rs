use anyhow::Context;
use mimux_models::{
    Profile, ProfileId, ProfileName, ProjectId, profiles::appearance::ProfileAppearance,
};
use sqlx::Acquire as _;
use thiserror::Error;

#[derive(Debug)]
pub struct ListProfiles;

#[derive(Debug, Error)]
pub enum ListProfilesError {
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Returns every profile in display order.
#[cqrsy::query]
pub async fn execute(
    _query: ListProfiles,
    connection: &mut sqlx::SqliteConnection,
) -> Result<Vec<Profile>, ListProfilesError> {
    let mut transaction = connection
        .begin()
        .await
        .context("starting profile list transaction")?;
    let profiles = load_profiles(&mut transaction).await?;
    transaction
        .commit()
        .await
        .context("committing profile list transaction")?;
    Ok(profiles)
}

async fn load_profiles(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
) -> anyhow::Result<Vec<Profile>> {
    let rows = sqlx::query!(
        r#"
        SELECT
            profile.profile_id AS "profile_id!",
            profile.name AS "profile_name!",
            profile.file_filter AS "file_filter!",
            profile.appearance_icon, profile.appearance_color, profile.terminal_layout_id,
            profile.shared_id,
            profile_project.project_id IS NOT NULL AS "is_member!: bool",
            project.project_id AS "project_id?"
        FROM profile
        LEFT JOIN profile_project
          ON profile_project.profile_id = profile.profile_id
        LEFT JOIN project
          ON project.project_id = profile_project.project_id
         AND profile_project.position IS NOT NULL
         AND project.paused_at IS NULL AND project.unmanaged_at IS NULL
        ORDER BY profile.position, profile_project.position
        "#,
    )
    .fetch_all(&mut **transaction)
    .await
    .context("reading ordered profiles")?;

    let mut profiles = Vec::new();
    let mut current_profile_id = None;
    for row in rows {
        let project = row
            .project_id
            .map(ProjectId::try_new)
            .transpose()
            .context("validating stored project identity")?;

        if current_profile_id != Some(row.profile_id) {
            current_profile_id = Some(row.profile_id);
            let profile_id =
                ProfileId::try_new(row.profile_id).context("validating stored profile identity")?;
            let profile_name =
                ProfileName::try_new(row.profile_name).context("validating stored profile name")?;
            let file_filter = row
                .file_filter
                .parse()
                .context("validating stored profile file filter")?;
            let appearance =
                ProfileAppearance::try_new(&row.appearance_icon, &row.appearance_color)
                    .context("validating stored profile appearance")?;
            profiles.push((
                profile_id,
                profile_name,
                Vec::new(),
                0_usize,
                file_filter,
                appearance,
                row.terminal_layout_id
                    .map(mimux_models::terminal_layout::TerminalLayoutId::try_new)
                    .transpose()
                    .context("validating stored profile terminal layout")?,
                row.shared_id
                    .map(mimux_models::workspace::ProfileSharedId::try_new)
                    .transpose()
                    .context("validating stored profile shared ID")?,
            ));
        }
        let (_, _, projects, project_count, ..) = profiles
            .last_mut()
            .context("grouping stored project with its profile")?;
        *project_count += usize::from(row.is_member);
        if let Some(project) = project {
            projects.push(project);
        }
    }

    profiles
        .into_iter()
        .map(
            |(
                profile_id,
                profile_name,
                projects,
                project_count,
                file_filter,
                appearance,
                terminal_layout,
                shared_id,
            )| {
                Profile::try_new(profile_id, profile_name, projects, file_filter, appearance)?
                    .try_with_project_count(project_count)
                    .map(|profile| {
                        profile
                            .with_terminal_layout(terminal_layout)
                            .with_shared_id(shared_id)
                    })
            },
        )
        .collect::<Result<Vec<_>, _>>()
        .context("validating stored profiles")
}
