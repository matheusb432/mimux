//! The tasks module's settings rows, one per project pwf tracks.

use std::collections::BTreeSet;

use pwf_models::project::ProjectId;

#[derive(Debug)]
pub(super) struct SettingsRow {
    pub(super) project_id: String,
    pub(super) tasks_kind: String,
    pub(super) tasks_path: String,
    pub(super) obsidian_vault: Option<String>,
    pub(super) snapshot_enabled: bool,
    pub(super) landing_mode: String,
    pub(super) landing_command: Option<String>,
}

// SQLx checks the complete literal query after this macro expands.
macro_rules! settings_query {
    ($suffix:literal $(, $argument:expr)* $(,)?) => {
        ::sqlx::query_as!(
            SettingsRow,
            r#"
            SELECT
                project_id AS "project_id!",
                tasks_kind AS "tasks_kind!",
                tasks_path AS "tasks_path!",
                obsidian_vault AS "obsidian_vault?",
                snapshot_enabled AS "snapshot_enabled!: bool",
                landing_mode AS "landing_mode!",
                landing_command AS "landing_command?"
            FROM tasks_project_settings
            "# + $suffix,
            $($argument),*
        )
    };
}

pub(super) async fn get(
    id: &ProjectId,
    connection: &mut sqlx::SqliteConnection,
) -> Result<Option<SettingsRow>, sqlx::Error> {
    let id = id.as_ref();
    settings_query!("WHERE project_id = ?", id)
        .fetch_optional(connection)
        .await
}

pub(super) async fn get_many(
    ids: &BTreeSet<ProjectId>,
    connection: &mut sqlx::SqliteConnection,
) -> Result<Vec<SettingsRow>, sqlx::Error> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let ids_json = serde_json::to_string(&ids.iter().map(ProjectId::as_ref).collect::<Vec<_>>())
        .map_err(|error| sqlx::Error::Encode(error.into()))?;
    settings_query!(
        "WHERE project_id IN (SELECT value FROM json_each(?)) ORDER BY project_id ASC",
        ids_json,
    )
    .fetch_all(connection)
    .await
}

pub(super) async fn list(
    connection: &mut sqlx::SqliteConnection,
) -> Result<Vec<SettingsRow>, sqlx::Error> {
    settings_query!("ORDER BY project_id ASC")
        .fetch_all(connection)
        .await
}

pub(super) async fn delete(
    id: &ProjectId,
    connection: &mut sqlx::SqliteConnection,
) -> Result<bool, sqlx::Error> {
    let id = id.as_ref();
    let deleted = sqlx::query!(
        "DELETE FROM tasks_project_settings WHERE project_id = ?",
        id
    )
    .execute(connection)
    .await?;
    Ok(deleted.rows_affected() != 0)
}

pub(super) async fn other_task_locations(
    excluded_id: &ProjectId,
    connection: &mut sqlx::SqliteConnection,
) -> Result<Vec<(String, String)>, sqlx::Error> {
    sqlx::query_as::<_, (String, String)>(
        "SELECT project_id, tasks_path FROM tasks_project_settings WHERE project_id != ? \
         ORDER BY project_id ASC",
    )
    .bind(excluded_id.as_ref())
    .fetch_all(connection)
    .await
}
