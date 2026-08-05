use anyhow::Context;
use mimux_models::{Profile, Profiles, ProjectAppearance};

pub(super) async fn load_profiles(
    connection: &mut sqlx::SqliteConnection,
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

    let rows = sqlx::query!(
        r#"
        SELECT
            profile.profile_id AS "profile_id!",
            profile.name AS "profile_name!",
            profile.all_files_enabled AS "all_files_enabled: bool",
            profile_project.project_session_name AS "project_session_name?",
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

    let mut profiles = Vec::<(String, Vec<(String, ProjectAppearance)>, bool)>::new();
    let mut profile_id = None;
    for row in rows {
        let project = match (
            row.project_session_name,
            row.appearance_icon,
            row.appearance_color,
        ) {
            (None, None, None) => None,
            (Some(project_session_name), Some(appearance_icon), Some(appearance_color)) => {
                let appearance = ProjectAppearance::try_new(appearance_icon, appearance_color)
                    .context("validating stored project appearance")?;
                Some((project_session_name, appearance))
            }
            _ => anyhow::bail!(
                "stored project row for profile {} has incomplete fields",
                row.profile_id
            ),
        };

        if profile_id != Some(row.profile_id) {
            profile_id = Some(row.profile_id);
            profiles.push((row.profile_name, Vec::new(), row.all_files_enabled));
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
        .map(|(profile_name, project_session_names, all_files_enabled)| {
            Profile::try_new_with_appearances(
                profile_name,
                project_session_names,
                all_files_enabled,
            )
        })
        .collect::<Result<Vec<_>, _>>()
        .context("validating stored profiles")?;
    Profiles::try_new(active_profile_name, profiles).context("validating stored active profile")
}
