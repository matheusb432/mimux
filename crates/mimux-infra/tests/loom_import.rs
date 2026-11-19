#![cfg(test)]

//! Loom's catalogue merges into core's projects and profiles once, keeping core's own values.

use std::path::Path;

use mimux_infra::projects::loom_import::{
    LOOM_SCHEMA_VERSION, LoomImport, LoomImportCounts, LoomLegacyPaths, import_loom_database,
};
use sqlx::{Connection as _, SqliteConnection, sqlite::SqliteConnectOptions};

async fn core_pool(root: &Path) -> sqlx::SqlitePool {
    let pool = mimux_infra::db::build_runtime_pool(&mimux_infra::db::database_path_in(root))
        .await
        .unwrap();
    for statement in [
        "INSERT INTO local_machine (local_machine_id, name) VALUES (1, 'tower')",
        "INSERT INTO project (project_id, display_name, directory, mux_session_name, paused_at, paused_by) \
         VALUES ('ALP', 'Alpha', '/home/user/alpha', 'alpha', NULL, NULL), \
                ('BET', 'Beta', '/home/user/beta', 'beta', '2026-01-01T00:00:00.000Z', 'id')",
        "INSERT INTO profile (name, position) VALUES ('work', 0)",
        "INSERT INTO profile_project (profile_id, project_id, position) \
         SELECT profile_id, 'ALP', 0 FROM profile WHERE name = 'work'",
    ] {
        sqlx::query(statement).execute(&pool).await.unwrap();
    }
    pool
}

async fn loom_database(path: &Path, schema_version: i64) {
    let mut connection = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true),
    )
    .await
    .unwrap();
    for statement in [
        "CREATE TABLE _sqlx_migrations (version INTEGER PRIMARY KEY, success INTEGER NOT NULL)",
        "CREATE TABLE project_sources (source_id INTEGER PRIMARY KEY, source_kind TEXT, source_value TEXT)",
        "CREATE TABLE projects (id TEXT PRIMARY KEY, source_id INTEGER, title TEXT, git_remote TEXT, \
         mux_session_name TEXT, affiliation TEXT, color TEXT, export_include_in_all INTEGER, \
         created_at TEXT, paused_at TEXT, unmanaged_at TEXT, paused_by TEXT)",
        "CREATE TABLE project_groups (project_id TEXT, group_name TEXT)",
        "CREATE TABLE project_profiles (profile_name TEXT PRIMARY KEY)",
        "CREATE TABLE project_profile_projects (profile_name TEXT, project_id TEXT, position INTEGER)",
        "INSERT INTO project_sources VALUES (1, 'directory', '~/alpha'), (2, 'directory', '~/beta'), \
         (3, 'directory', '~/gamma'), (4, 'directory', '~/clash')",
        "INSERT INTO projects VALUES \
         ('ALP', 1, 'alpha-repo', 'git@example.com:alpha.git', 'alp', 'work', '#ef7c1a', 0, \
          '2025-01-01T00:00:00.000Z', NULL, NULL, NULL), \
         ('BET', 2, 'Beta', NULL, 'beta', 'personal', NULL, 1, \
          '2025-01-01T00:00:00.000Z', '2026-01-01T00:00:00.000Z', NULL, 'affiliation'), \
         ('GAM', 3, 'Gamma', 'git@example.com:gamma.git', 'gam', 'personal', NULL, 1, \
          '2025-02-01T00:00:00.000Z', NULL, '2026-02-01T00:00:00.000Z', NULL), \
         ('CLA', 4, 'alpha', NULL, 'cla', 'personal', NULL, 1, \
          '2025-02-01T00:00:00.000Z', NULL, NULL, NULL)",
        "INSERT INTO project_groups VALUES ('ALP', 'rust'), ('ALP', 'cli'), ('GAM', 'rust')",
        "INSERT INTO project_profiles VALUES ('gus'), ('work')",
        "INSERT INTO project_profile_projects VALUES ('gus', 'BET', 0), ('gus', 'ALP', 1), \
         ('work', 'ALP', 0), ('work', 'GAM', 1)",
    ] {
        sqlx::query(statement)
            .execute(&mut connection)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO _sqlx_migrations VALUES (?1, 1)")
        .bind(schema_version)
        .execute(&mut connection)
        .await
        .unwrap();
    connection.close().await.unwrap();
}

type ProjectRow = (
    String,
    String,
    String,
    Option<String>,
    i64,
    Option<String>,
    Option<String>,
);

async fn assert_projects_groups_and_members(pool: &sqlx::SqlitePool) {
    let projects: Vec<ProjectRow> = sqlx::query_as(
        "SELECT project_id, display_name, directory, git_remote, include_in_full_export, \
             paused_by, unmanaged_at FROM project ORDER BY project_id",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(
        projects,
        vec![
            (
                "ALP".into(),
                "Alpha".into(),
                "/home/user/alpha".into(),
                Some("git@example.com:alpha.git".into()),
                0,
                None,
                None
            ),
            (
                "BET".into(),
                "Beta".into(),
                "/home/user/beta".into(),
                None,
                1,
                Some("affiliation".into()),
                None
            ),
            (
                "GAM".into(),
                "Gamma".into(),
                "/home/user/gamma".into(),
                Some("git@example.com:gamma.git".into()),
                1,
                None,
                Some("2026-02-01T00:00:00.000Z".into())
            ),
        ]
    );
    let groups: Vec<(String, String)> =
        sqlx::query_as("SELECT project_id, group_name FROM project_group ORDER BY 1, 2")
            .fetch_all(pool)
            .await
            .unwrap();
    assert_eq!(
        groups,
        vec![
            ("ALP".into(), "cli".into()),
            ("ALP".into(), "rust".into()),
            ("GAM".into(), "rust".into())
        ]
    );
    let members: Vec<(String, String, Option<i64>)> = sqlx::query_as(
        "SELECT profile.name, profile_project.project_id, profile_project.position \
         FROM profile_project JOIN profile USING (profile_id) \
         ORDER BY profile.name, profile_project.position IS NULL, profile_project.position",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(
        members,
        vec![
            ("gus".into(), "ALP".into(), Some(0)),
            ("gus".into(), "BET".into(), None),
            ("work".into(), "ALP".into(), Some(0)),
            ("work".into(), "GAM".into(), None),
        ]
    );
}

#[tokio::test]
async fn loom_fields_groups_projects_and_profiles_merge_into_core_once() {
    let directory = tempfile::tempdir().unwrap();
    let pool = core_pool(directory.path()).await;
    let loom = directory.path().join("loom");
    std::fs::create_dir_all(&loom).unwrap();
    let paths = LoomLegacyPaths::from_data_directory(&loom);
    loom_database(&paths.database, LOOM_SCHEMA_VERSION).await;

    assert_eq!(
        import_loom_database(&pool, &paths, Path::new("/home/user"))
            .await
            .unwrap(),
        LoomImport::Imported(LoomImportCounts {
            projects_updated: 2,
            projects_added: 1,
            projects_skipped: vec!["CLA".to_owned()],
            profiles_added: 1,
            profile_members_added: 3,
        })
    );
    assert_projects_groups_and_members(&pool).await;

    assert!(!paths.database.exists());
    assert!(loom.join("loom.sqlite3.imported").exists());
    assert_eq!(
        import_loom_database(&pool, &paths, Path::new("/home/user"))
            .await
            .unwrap(),
        LoomImport::Absent
    );
}

#[tokio::test]
async fn a_catalogue_at_another_loom_migration_is_refused_and_left_in_place() {
    let directory = tempfile::tempdir().unwrap();
    let pool = core_pool(directory.path()).await;
    let paths = LoomLegacyPaths::from_data_directory(directory.path());
    loom_database(&paths.database, LOOM_SCHEMA_VERSION - 1).await;

    let error = import_loom_database(&pool, &paths, Path::new("/home/user"))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("loom migration"), "{error}");
    assert!(paths.database.exists());
    let groups: i64 = sqlx::query_scalar("SELECT count(*) FROM project_group")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(groups, 0);
}
