use anyhow::Context;
use models::{TabProfile, TabProfiles};

pub(super) async fn load_tab_profiles(
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<TabProfiles> {
    let active_profile = sqlx::query_scalar!(
        r#"
        SELECT tab_profile.name AS "active_profile?"
        FROM tab_profile_state
        LEFT JOIN tab_profile
          ON tab_profile.tab_profile_id = tab_profile_state.tab_profile_id_active
        WHERE tab_profile_state.tab_profile_state_id = 1
        "#,
    )
    .fetch_one(&mut *connection)
    .await
    .context("reading active tab profile")?;

    let rows = sqlx::query!(
        r#"
        SELECT
            tab_profile.tab_profile_id AS "tab_profile_id!",
            tab_profile.name AS "profile_name!",
            tab_profile.all_files_enabled AS "all_files_enabled: bool",
            tab_profile_tab.session_name AS "tab_name?"
        FROM tab_profile
        LEFT JOIN tab_profile_tab
          ON tab_profile_tab.tab_profile_id = tab_profile.tab_profile_id
        ORDER BY tab_profile.position, tab_profile_tab.position
        "#,
    )
    .fetch_all(&mut *connection)
    .await
    .context("reading ordered tab profiles")?;

    let mut profiles = Vec::<(String, Vec<String>, bool)>::new();
    let mut tab_profile_id = None;
    for row in rows {
        if tab_profile_id != Some(row.tab_profile_id) {
            tab_profile_id = Some(row.tab_profile_id);
            profiles.push((row.profile_name, Vec::new(), row.all_files_enabled));
        }
        if let Some(tab_name) = row.tab_name {
            profiles
                .last_mut()
                .expect("a profile is inserted before its tabs")
                .1
                .push(tab_name);
        }
    }

    let profiles = profiles
        .into_iter()
        .map(|(name, tabs, all_files_enabled)| TabProfile::try_new(name, tabs, all_files_enabled))
        .collect::<Result<Vec<_>, _>>()
        .context("validating stored tab profiles")?;
    TabProfiles::try_new(active_profile, profiles).context("validating stored active tab profile")
}
