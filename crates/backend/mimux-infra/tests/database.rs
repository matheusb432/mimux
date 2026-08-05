#![cfg(test)]

use std::{fs, path::Path};

async fn migrated_pool(root: &Path) -> sqlx::SqlitePool {
    let pool = mimux_infra::db::build_pool(&mimux_infra::db::database_path_in(root))
        .await
        .unwrap();
    mimux_infra::db::migrate_database(&pool).await.unwrap();
    pool
}

async fn pool_before_file_access_migration(root: &Path) -> sqlx::SqlitePool {
    pool_with_migrations(
        root,
        &[(
            "20260724000000_create_tab_profiles.sql",
            include_str!("../migrations/20260724000000_create_tab_profiles.sql"),
        )],
    )
    .await
}

async fn pool_before_profile_rename_migration(root: &Path) -> sqlx::SqlitePool {
    pool_with_migrations(
        root,
        &[
            (
                "20260724000000_create_tab_profiles.sql",
                include_str!("../migrations/20260724000000_create_tab_profiles.sql"),
            ),
            (
                "20260726000000_add_tab_profile_all_files.sql",
                include_str!("../migrations/20260726000000_add_tab_profile_all_files.sql"),
            ),
        ],
    )
    .await
}

async fn pool_before_project_appearance_migration(root: &Path) -> sqlx::SqlitePool {
    pool_with_migrations(
        root,
        &[
            (
                "20260724000000_create_tab_profiles.sql",
                include_str!("../migrations/20260724000000_create_tab_profiles.sql"),
            ),
            (
                "20260726000000_add_tab_profile_all_files.sql",
                include_str!("../migrations/20260726000000_add_tab_profile_all_files.sql"),
            ),
            (
                "20260729000000_rename_profiles.sql",
                include_str!("../migrations/20260729000000_rename_profiles.sql"),
            ),
        ],
    )
    .await
}

async fn pool_with_migrations(root: &Path, migration_files: &[(&str, &str)]) -> sqlx::SqlitePool {
    let pool = mimux_infra::db::build_pool(&mimux_infra::db::database_path_in(root))
        .await
        .unwrap();
    let migrations = root.join("migrations");
    fs::create_dir(&migrations).unwrap();
    for (name, contents) in migration_files {
        fs::write(migrations.join(name), contents).unwrap();
    }
    sqlx::migrate::Migrator::new(migrations)
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    pool
}

#[test]
fn database_path_uses_the_application_name() {
    assert_eq!(
        mimux_infra::db::database_path_in(Path::new("/data")),
        std::path::PathBuf::from("/data/mimux/mimux.db")
    );
}

#[tokio::test]
async fn migration_creates_the_singleton_profile_state_row() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;

    let state_count: i64 = sqlx::query_scalar("SELECT count(*) FROM profile_state")
        .fetch_one(&pool)
        .await
        .unwrap();

    assert_eq!(state_count, 1);
}

#[tokio::test]
async fn profile_file_access_defaults_to_disabled_after_upgrade_and_insert() {
    let directory = tempfile::tempdir().unwrap();
    let pool = pool_before_file_access_migration(directory.path()).await;
    sqlx::query("INSERT INTO tab_profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();

    mimux_infra::db::migrate_database(&pool).await.unwrap();

    let migrated_enabled: bool =
        sqlx::query_scalar("SELECT all_files_enabled FROM profile WHERE name = 'work'")
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query("INSERT INTO profile (name, position) VALUES ('personal', 1)")
        .execute(&pool)
        .await
        .unwrap();
    let inserted_enabled: bool =
        sqlx::query_scalar("SELECT all_files_enabled FROM profile WHERE name = 'personal'")
            .fetch_one(&pool)
            .await
            .unwrap();

    assert!(!migrated_enabled);
    assert!(!inserted_enabled);
}

#[tokio::test]
async fn profile_rename_preserves_profiles_projects_and_active_state() {
    let directory = tempfile::tempdir().unwrap();
    let pool = pool_before_profile_rename_migration(directory.path()).await;
    sqlx::query(
        "INSERT INTO tab_profile (name, position, all_files_enabled) \
         VALUES ('work', 0, 1), ('personal', 1, 0)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO tab_profile_tab (tab_profile_id, session_name, position) \
         VALUES (1, 'mimux', 0), (1, 'loom', 1)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE tab_profile_state \
         SET tab_profile_id_active = 1 \
         WHERE tab_profile_state_id = 1",
    )
    .execute(&pool)
    .await
    .unwrap();

    mimux_infra::db::migrate_database(&pool).await.unwrap();

    let profiles: Vec<(String, i64, bool)> =
        sqlx::query_as("SELECT name, position, all_files_enabled FROM profile ORDER BY position")
            .fetch_all(&pool)
            .await
            .unwrap();
    let projects: Vec<(String, i64)> = sqlx::query_as(
        "SELECT project_session_name, position FROM profile_project ORDER BY position",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let active_profile: String = sqlx::query_scalar(
        "SELECT profile.name \
         FROM profile_state \
         JOIN profile ON profile.profile_id = profile_state.active_profile_id \
         WHERE profile_state.profile_state_id = 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    assert_eq!(
        profiles,
        vec![("work".into(), 0, true), ("personal".into(), 1, false)]
    );
    assert_eq!(projects, vec![("mimux".into(), 0), ("loom".into(), 1)]);
    assert_eq!(active_profile, "work");
}

#[tokio::test]
async fn profile_project_rejects_an_unknown_profile() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;

    let error = sqlx::query(
        "INSERT INTO profile_project (profile_id, project_session_name, position) \
         VALUES (99, 'shell', 0)",
    )
    .execute(&pool)
    .await
    .unwrap_err();

    assert!(error.to_string().contains("FOREIGN KEY constraint failed"));
}

#[tokio::test]
async fn project_appearance_upgrade_and_new_rows_use_the_locked_default() {
    let directory = tempfile::tempdir().unwrap();
    let pool = pool_before_project_appearance_migration(directory.path()).await;
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_session_name, position) \
         VALUES (1, 'existing', 0)",
    )
    .execute(&pool)
    .await
    .unwrap();

    mimux_infra::db::migrate_database(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_session_name, position) \
         VALUES (1, 'new', 1)",
    )
    .execute(&pool)
    .await
    .unwrap();

    let appearances: Vec<(String, String)> = sqlx::query_as(
        "SELECT appearance_icon, appearance_color \
         FROM profile_project ORDER BY position",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        appearances,
        [
            ("folder-git-2".into(), "orange".into()),
            ("folder-git-2".into(), "orange".into()),
        ]
    );
    assert!(
        sqlx::query(
            "UPDATE profile_project SET appearance_color = 'beige' \
             WHERE project_session_name = 'new'",
        )
        .execute(&pool)
        .await
        .is_err()
    );
}

#[tokio::test]
async fn profile_rejects_duplicate_positions() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();

    assert!(
        sqlx::query("INSERT INTO profile (name, position) VALUES ('personal', 0)")
            .execute(&pool)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn profile_project_rejects_duplicate_project_session_names_within_one_profile() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_session_name, position) \
         VALUES (1, 'shell', 0)",
    )
    .execute(&pool)
    .await
    .unwrap();

    assert!(
        sqlx::query(
            "INSERT INTO profile_project (profile_id, project_session_name, position) \
         VALUES (1, 'shell', 1)",
        )
        .execute(&pool)
        .await
        .is_err()
    );
}

#[tokio::test]
async fn database_pool_enforces_foreign_keys_and_wal_journal_mode() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;

    let foreign_keys: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
        .fetch_one(&pool)
        .await
        .unwrap();
    let journal_mode: String = sqlx::query_scalar("PRAGMA journal_mode")
        .fetch_one(&pool)
        .await
        .unwrap();

    assert_eq!(foreign_keys, 1);
    assert_eq!(journal_mode, "wal");
}
