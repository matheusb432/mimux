use std::{
    hash::{DefaultHasher, Hash as _, Hasher as _},
    path::{Path, PathBuf},
};

use pwf_infra::{database::FIXTURE_MIGRATOR, project_catalogue_fake::FakeProjectCatalogue};
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteSynchronous},
};
use tempfile::TempDir;

/// A fresh database with core's and the tasks catalog applied, which lives as long as the
/// returned directory.
///
/// Applying every migration takes seconds, mostly in fsyncs, and nextest runs each test in its
/// own process, so the first tests to run migrate one template per catalog set and every test
/// copies it. Tests do not need durability, so the copy skips fsyncs.
pub(crate) async fn migrated_database() -> (SqlitePool, TempDir) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("pwf.sqlite3");
    copy_migrated_database(&path).await;
    let pool = SqlitePool::connect_with(connect_options(&path))
        .await
        .unwrap();
    (pool, directory)
}

/// Writes a database with core's and the tasks catalog applied at `path`, for tests that open it
/// through production's pool options.
pub(crate) async fn copy_migrated_database(path: &Path) {
    std::fs::copy(migrated_template().await, path).unwrap();
}

async fn migrated_template() -> PathBuf {
    let mut catalogs = DefaultHasher::new();
    for migration in FIXTURE_MIGRATOR.iter() {
        migration.version.hash(&mut catalogs);
        migration.checksum.hash(&mut catalogs);
    }
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let template = directory.join(format!("pwf-tests-{:016x}.sqlite3", catalogs.finish()));
    if template.exists() {
        return template;
    }
    // Concurrent first tests each build their own staging copy and rename it into place, so a
    // reader never sees a partly migrated template.
    let staging = tempfile::NamedTempFile::new_in(directory).unwrap();
    let pool = SqlitePool::connect_with(connect_options(staging.path()))
        .await
        .unwrap();
    FIXTURE_MIGRATOR.run(&pool).await.unwrap();
    pool.close().await;
    staging.persist(&template).unwrap();
    template
}

fn connect_options(path: &Path) -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .filename(path)
        .synchronous(SqliteSynchronous::Off)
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
    FakeProjectCatalogue::insert(pool, project_id.as_ref(), title, source_value, is_paused)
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
