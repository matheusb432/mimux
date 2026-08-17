use anyhow::Context;
use mimux_models::{
    Profile, ProfileFileFilter, ProfileName, Profiles, Project, ProjectAppearance, ProjectColor,
    ProjectIcon, ProjectId,
};

pub(super) async fn load_profiles(
    connection: &mut sqlx::SqliteConnection,
    projects: &[Project],
) -> anyhow::Result<Profiles> {
    let active_profile_name = sqlx::query_scalar!(
        r#"
        SELECT profile.name AS "active_profile?"
        FROM profile_state
        LEFT JOIN profile
          ON profile.profile_id = profile_state.active_profile_id
        WHERE profile_state.profile_state_id = 1
        "#,
    )
    .fetch_one(&mut *connection)
    .await
    .context("reading active profile")?;
    let active_profile_name = active_profile_name
        .map(ProfileName::try_new)
        .transpose()
        .context("validating stored active profile name")?;

    let rows = sqlx::query!(
        r#"
        SELECT
            profile.profile_id AS "profile_id!",
            profile.name AS "profile_name!",
            profile.file_filter AS "file_filter!",
            profile_project.project_id AS "project_id?",
            profile_project.appearance_icon AS "appearance_icon?",
            profile_project.appearance_color AS "appearance_color?"
        FROM profile
        LEFT JOIN profile_project
          ON profile_project.profile_id = profile.profile_id
        ORDER BY profile.position, profile_project.position
        "#,
    )
    .fetch_all(&mut *connection)
    .await
    .context("reading ordered profiles")?;

    let mut profiles = Vec::<(
        ProfileName,
        Vec<(ProjectId, ProjectAppearance)>,
        ProfileFileFilter,
    )>::new();
    let mut profile_id = None;
    for row in rows {
        let project = match (row.project_id, row.appearance_icon, row.appearance_color) {
            (None, None, None) => None,
            (Some(project_id), Some(appearance_icon), appearance_color) => {
                let project_id =
                    ProjectId::try_new(project_id).context("validating stored project identity")?;
                let color_override = appearance_color
                    .map(ProjectColor::try_new)
                    .transpose()
                    .context("validating stored project color override")?;
                let project_color = projects
                    .iter()
                    .find(|project| project.id() == &project_id)
                    .map(Project::color);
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
