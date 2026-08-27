use anyhow::Context;
use mimux_models::{
    Profile, ProfileName, Profiles, ProjectAppearance, ProjectColor, ProjectIcon, ProjectId,
};

pub(crate) async fn compact_project_positions_after(
    connection: &mut sqlx::SqliteConnection,
    profile_id: i64,
    removed_position: i64,
) -> anyhow::Result<()> {
    let row_count = sqlx::query_scalar!(
        "SELECT COUNT(position) FROM profile_project WHERE profile_id = ?1",
        profile_id,
    )
    .fetch_one(&mut *connection)
    .await
    .context("counting ordered profile projects")?;
    let offset = row_count + 1;
    sqlx::query!(
        "UPDATE profile_project \
         SET position = position + ?1 \
         WHERE profile_id = ?2 AND position > ?3",
        offset,
        profile_id,
        removed_position,
    )
    .execute(&mut *connection)
    .await
    .context("moving later profile projects to temporary positions")?;
    sqlx::query!(
        "UPDATE profile_project \
         SET position = position - ?1 - 1 \
         WHERE profile_id = ?2 AND position >= ?3 + ?1 + 1",
        offset,
        profile_id,
        removed_position,
    )
    .execute(connection)
    .await
    .context("compacting later profile project positions")?;

    Ok(())
}

async fn load_active_profile_name(
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<Option<ProfileName>> {
    let active_profile_name = sqlx::query_scalar!(
        r#"
        SELECT profile.name AS "active_profile?"
        FROM profile_state
        LEFT JOIN profile
          ON profile.profile_id = profile_state.active_profile_id
        WHERE profile_state.profile_state_id = 1
        "#,
    )
    .fetch_one(connection)
    .await
    .context("reading active profile")?;
    active_profile_name
        .map(ProfileName::try_new)
        .transpose()
        .context("validating stored active profile name")
}

pub(super) async fn load_profiles(
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<Profiles> {
    let active_profile_name = load_active_profile_name(connection).await?;

    let rows = sqlx::query!(
        r#"
        SELECT
            profile.profile_id AS "profile_id!",
            profile.name AS "profile_name!",
            profile.file_filter AS "file_filter!",
            project.project_id AS "project_id?",
            project.color AS "project_color?",
            project.appearance_icon AS "appearance_icon?",
            project.appearance_color_override AS "appearance_color_override?"
        FROM profile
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
        ORDER BY profile.position, profile_project.position
        "#,
    )
    .fetch_all(&mut *connection)
    .await
    .context("reading ordered profiles")?;

    let mut profiles = Vec::new();
    let mut profile_id = None;
    for row in rows {
        let project = match (
            row.project_id,
            row.project_color,
            row.appearance_icon,
            row.appearance_color_override,
        ) {
            (None, None, None, None) => None,
            (Some(project_id), project_color, Some(appearance_icon), appearance_color_override) => {
                let project_id =
                    ProjectId::try_new(project_id).context("validating stored project identity")?;
                let project_color = project_color
                    .map(ProjectColor::try_new)
                    .transpose()
                    .context("validating stored project color")?;
                let color_override = appearance_color_override
                    .map(ProjectColor::try_new)
                    .transpose()
                    .context("validating stored project color override")?;
                let icon = ProjectIcon::try_new(appearance_icon)
                    .context("validating stored project icon")?;
                let color = ProjectColor::resolve(color_override, project_color);
                let appearance = match color_override {
                    Some(_) => ProjectAppearance::with_color_override(icon, color),
                    None => ProjectAppearance::with_inherited_color(icon, color),
                };
                Some((project_id, appearance))
            }
            _ => anyhow::bail!(
                "stored project row for profile {} has incomplete fields",
                row.profile_id
            ),
        };

        if profile_id != Some(row.profile_id) {
            profile_id = Some(row.profile_id);
            let profile_name =
                ProfileName::try_new(row.profile_name).context("validating stored profile name")?;
            let file_filter = row
                .file_filter
                .parse()
                .context("validating stored profile file filter")?;
            profiles.push((profile_name, Vec::new(), file_filter));
        }
        if let Some(project) = project {
            profiles
                .last_mut()
                .context("grouping stored project with its profile")?
                .1
                .push(project);
        }
    }

    let profiles = profiles
        .into_iter()
        .map(|(profile_name, project_ids, file_filter)| {
            Profile::try_new_with_appearances(profile_name, project_ids, file_filter)
        })
        .collect::<Result<Vec<_>, _>>()
        .context("validating stored profiles")?;
    Profiles::try_new(active_profile_name, profiles).context("validating stored active profile")
}
