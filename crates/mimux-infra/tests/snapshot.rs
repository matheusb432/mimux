#![cfg(test)]

use std::path::{Path, PathBuf};

async fn migrated_database(root: &Path, profile_names: &[&str], active: Option<&str>) -> PathBuf {
    let database_path = mimux_infra::db::database_path_in(root);
    let migration_pool = mimux_infra::db::build_migration_pool(&database_path)
        .await
        .unwrap();
    mimux_infra::db::migrate_database(&database_path, &migration_pool)
        .await
        .unwrap();
    migration_pool.close().await;
    let pool = mimux_infra::db::build_runtime_pool(&database_path)
        .await
        .unwrap();
    for (position, name) in profile_names.iter().enumerate() {
        sqlx::query("INSERT INTO profile (name, position, appearance_color) VALUES (?1, ?2, ?3)")
            .bind(name)
            .bind(i64::try_from(position).unwrap())
            .bind(format!("#1020{position:02x}"))
            .execute(&pool)
            .await
            .unwrap();
    }
    sqlx::query(
        "UPDATE profile_state SET active_profile_id = \
         (SELECT profile_id FROM profile WHERE name = ?1) WHERE profile_state_id = 1",
    )
    .bind(active)
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;
    database_path
}

async fn active_profile_name(database: &Path) -> Option<String> {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(database))
        .await
        .unwrap();
    let name = sqlx::query_scalar(
        "SELECT profile.name FROM profile_state \
         LEFT JOIN profile ON profile.profile_id = profile_state.active_profile_id \
         WHERE profile_state_id = 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    pool.close().await;
    name
}

async fn exported_snapshot(directory: &Path) -> PathBuf {
    let source =
        migrated_database(&directory.join("source"), &["work", "phone"], Some("phone")).await;
    let snapshot = directory.join("snapshot.db");
    mimux_infra::snapshot::export_database_snapshot(&source, &snapshot)
        .await
        .unwrap();
    snapshot
}

#[tokio::test]
async fn export_omits_the_active_profile() {
    let directory = tempfile::tempdir().unwrap();

    let snapshot = exported_snapshot(directory.path()).await;

    assert_eq!(active_profile_name(&snapshot).await, None);
}

#[tokio::test]
async fn import_keeps_the_receivers_active_profile_when_the_snapshot_has_it() {
    let directory = tempfile::tempdir().unwrap();
    let snapshot = exported_snapshot(directory.path()).await;
    let receiver = migrated_database(
        &directory.path().join("receiver"),
        &["work", "phone"],
        Some("work"),
    )
    .await;
    let staged = directory.path().join("staged.db");

    mimux_infra::snapshot::stage_database_snapshot(&snapshot, &staged, &receiver)
        .await
        .unwrap();

    assert_eq!(active_profile_name(&staged).await.as_deref(), Some("work"));
}

#[tokio::test]
async fn import_clears_an_active_profile_the_snapshot_lacks() {
    let directory = tempfile::tempdir().unwrap();
    let snapshot = exported_snapshot(directory.path()).await;
    let receiver = migrated_database(
        &directory.path().join("receiver"),
        &["work", "phone", "laptop"],
        Some("laptop"),
    )
    .await;
    let staged = directory.path().join("staged.db");

    mimux_infra::snapshot::stage_database_snapshot(&snapshot, &staged, &receiver)
        .await
        .unwrap();

    assert_eq!(active_profile_name(&staged).await, None);
}

async fn seed_project_tabs(database: &Path, tabs: &[(Option<&str>, &str)]) {
    let pool = mimux_infra::db::build_runtime_pool(database).await.unwrap();
    sqlx::query(
        "INSERT OR IGNORE INTO project (project_id, display_name, directory, mux_session_name) \
         VALUES ('ALP', 'Alpha', '/projects/alpha', 'alpha')",
    )
    .execute(&pool)
    .await
    .unwrap();
    for (host, session) in tabs {
        sqlx::query(
            "INSERT INTO project_terminal_tab (project_id, host, session_name) \
             VALUES ('ALP', ?1, ?2)",
        )
        .bind(host)
        .bind(session)
        .execute(&pool)
        .await
        .unwrap();
    }
    pool.close().await;
}

async fn saved_tabs(database: &Path) -> Vec<(Option<String>, String)> {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(database))
        .await
        .unwrap();
    let tabs = sqlx::query_as(
        "SELECT host, session_name FROM project_terminal_tab ORDER BY host, session_name",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    pool.close().await;
    tabs
}

#[tokio::test]
async fn handoff_carries_this_machines_tabs_and_keeps_each_machines_remote_tabs() {
    let directory = tempfile::tempdir().unwrap();
    let source = migrated_database(&directory.path().join("source"), &["work"], None).await;
    seed_project_tabs(&source, &[(None, "alpha"), (Some("desk"), "alpha-1")]).await;
    let snapshot = directory.path().join("snapshot.db");
    mimux_infra::snapshot::export_database_snapshot(&source, &snapshot)
        .await
        .unwrap();
    assert_eq!(saved_tabs(&snapshot).await, [(None, "alpha".to_owned())]);

    let receiver = migrated_database(&directory.path().join("receiver"), &["work"], None).await;
    seed_project_tabs(
        &receiver,
        &[(None, "alpha-3"), (Some("notebook"), "alpha-2")],
    )
    .await;
    let staged = directory.path().join("staged.db");
    mimux_infra::snapshot::stage_database_snapshot(&snapshot, &staged, &receiver)
        .await
        .unwrap();

    assert_eq!(
        saved_tabs(&staged).await,
        [
            (None, "alpha".to_owned()),
            (Some("notebook".to_owned()), "alpha-2".to_owned())
        ]
    );
}
