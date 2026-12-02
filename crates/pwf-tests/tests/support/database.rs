use std::path::Path;

use pwf_infra::project_catalogue_fake::FakeProjectCatalogue;
use sqlx::SqlitePool;
use tempfile::TempDir;

/// A fresh database with core's and the tasks catalog applied, which lives as long as the
/// returned directory.
pub(crate) async fn migrated_database() -> (SqlitePool, TempDir) {
    pwf_infra::database::migrated_test_database().await.unwrap()
}

/// Writes a database with core's and the tasks catalog applied at `path`, for tests that open it
/// through production's pool options.
pub(crate) async fn copy_migrated_database(path: &Path) {
    pwf_infra::database::copy_migrated_database(path)
        .await
        .unwrap();
}

/// Adds a project pwf tracks: the catalogue's project at `source_value` and pwf's settings.
pub(crate) async fn insert_project(
    pool: &SqlitePool,
    project_id: &str,
    title: &str,
    source_value: &str,
    tasks_path: &str,
    is_paused: bool,
) {
    let project_id = project_id
        .parse::<pwf_models::project::ProjectId>()
        .unwrap();
    let status = if is_paused {
        pwf_models::project::ProjectStatus::Paused
    } else {
        pwf_models::project::ProjectStatus::Active
    };
    FakeProjectCatalogue::insert(pool, project_id.as_ref(), title, source_value, status)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO tasks_project_settings (project_id, tasks_kind, tasks_path)
        VALUES (?, 'directory', ?)",
    )
    .bind(project_id.as_ref())
    .bind(tasks_path)
    .execute(pool)
    .await
    .unwrap();
}

pub(crate) async fn insert_unrelated_invalid_project(pool: &SqlitePool) {
    insert_project(
        pool,
        "BAD",
        "invalid-unrelated",
        "/work/bad",
        "/tasks/bad",
        false,
    )
    .await;
    sqlx::query("UPDATE tasks_project_settings SET tasks_path = '' WHERE project_id = 'BAD'")
        .execute(pool)
        .await
        .unwrap();
}
