pub mod add_profile_projects;
pub mod create_profile;
pub mod delete_profile;
pub mod delete_profile_project;
pub mod ensure_active_profile;
pub mod get_active_profile;
pub mod get_profile;
pub mod list_profiles;
pub mod move_profile_project;
pub mod profile_project_store;
pub mod set_active_profile;
pub mod set_profile_file_filter;
pub mod update_profile;
pub mod update_profile_appearance;
pub mod update_profile_terminal_layout;

use anyhow::Context as _;
use mimux_models::{PROFILE_PROJECTS_MAX, PROFILE_TERMINAL_TABS_MAX};

pub(crate) fn profile_project_limit_reached_after_addition(
    project_added: bool,
    profile_project_count: i64,
) -> bool {
    project_added
        && usize::try_from(profile_project_count).unwrap_or(usize::MAX) > PROFILE_PROJECTS_MAX
}

pub(crate) async fn profile_terminal_tab_limit_reached(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    profile_id: i64,
) -> anyhow::Result<bool> {
    let count = sqlx::query_scalar!(
        "SELECT COUNT(project_terminal_tab.session_name) \
         FROM profile_project \
         JOIN project ON project.project_id = profile_project.project_id \
         JOIN project_terminal_tab \
           ON project_terminal_tab.project_id = profile_project.project_id \
         WHERE profile_project.profile_id = ?1 \
           AND profile_project.position IS NOT NULL \
           AND project.paused_at IS NULL AND project.unmanaged_at IS NULL",
        profile_id,
    )
    .fetch_one(&mut **transaction)
    .await
    .context("counting profile terminal tabs after project membership change")?;
    Ok(usize::try_from(count).unwrap_or(usize::MAX) > PROFILE_TERMINAL_TABS_MAX)
}

pub(crate) async fn compact_project_positions_after(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    profile_id: i64,
    removed_position: i64,
) -> anyhow::Result<()> {
    let row_count = sqlx::query_scalar!(
        "SELECT COUNT(position) FROM profile_project WHERE profile_id = ?1",
        profile_id,
    )
    .fetch_one(&mut **transaction)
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
    .execute(&mut **transaction)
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
    .execute(&mut **transaction)
    .await
    .context("compacting later profile project positions")?;

    Ok(())
}
