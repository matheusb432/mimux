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

const PROFILE_PROJECTS_MAX: i64 = 30;

pub(crate) fn profile_project_limit_reached_after_addition(
    project_added: bool,
    profile_project_count: i64,
) -> bool {
    project_added && profile_project_count > PROFILE_PROJECTS_MAX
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
