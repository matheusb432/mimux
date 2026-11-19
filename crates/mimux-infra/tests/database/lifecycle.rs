//! Locating, creating, migrating, and checking the database, its pool settings, and the singleton
//! rows migrations seed.

use super::*;

#[test]
fn database_path_uses_the_application_name() {
    assert_eq!(
        mimux_infra::db::database_path_in(Path::new("/data")),
        std::path::PathBuf::from("/data/mimux/mimux.db")
    );
}

#[tokio::test]
async fn runtime_pool_creates_and_migrates_a_missing_database() {
    let directory = tempfile::tempdir().unwrap();
    let database_path = mimux_infra::db::database_path_in(directory.path());

    let pool = mimux_infra::db::build_runtime_pool(&database_path)
        .await
        .unwrap();

    assert!(database_path.exists());
    mimux_infra::db::check_database_ready(&pool).await.unwrap();
}

#[tokio::test]
async fn migrator_creates_the_database_idempotently_and_runtime_accepts_it() {
    let directory = tempfile::tempdir().unwrap();
    let database_path = mimux_infra::db::database_path_in(directory.path());
    let migration_pool = mimux_infra::db::build_migration_pool(&database_path)
        .await
        .unwrap();

    mimux_infra::db::migrate_database(&database_path, &migration_pool)
        .await
        .unwrap();
    mimux_infra::db::migrate_database(&database_path, &migration_pool)
        .await
        .unwrap();
    migration_pool.close().await;

    let runtime_pool = mimux_infra::db::build_runtime_pool(&database_path)
        .await
        .unwrap();
    mimux_infra::db::check_database_ready(&runtime_pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn each_module_catalog_applies_with_its_own_ledger_and_readiness_checks_both() {
    let directory = tempfile::tempdir().unwrap();
    let database_path = mimux_infra::db::database_path_in(directory.path());
    let pool = mimux_infra::db::build_runtime_pool(&database_path)
        .await
        .unwrap();
    let ledgers: Vec<(String, i64)> = sqlx::query_as(
        "SELECT '_sqlx_migrations', count(*) FROM _sqlx_migrations \
         UNION ALL SELECT '_sqlx_migrations_git', count(*) FROM _sqlx_migrations_git \
         UNION ALL SELECT '_sqlx_migrations_tasks', count(*) FROM _sqlx_migrations_tasks",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let git_tables: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sqlite_schema WHERE type = 'table' AND name LIKE 'git\\_%' ESCAPE '\\'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    assert!(
        ledgers.iter().all(|(_, applied)| *applied > 0),
        "{ledgers:?}"
    );
    assert!(git_tables > 0);

    sqlx::query("DROP TABLE _sqlx_migrations_git")
        .execute(&pool)
        .await
        .unwrap();
    let error = mimux_infra::db::check_database_ready(&pool)
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("_sqlx_migrations_git"),
        "{error}"
    );
}

#[tokio::test]
async fn readiness_rejects_an_unmigrated_database_without_creating_the_ledger() {
    let directory = tempfile::tempdir().unwrap();
    let database_path = mimux_infra::db::database_path_in(directory.path());
    let pool = mimux_infra::db::build_migration_pool(&database_path)
        .await
        .unwrap();

    let error = mimux_infra::db::check_database_ready(&pool)
        .await
        .unwrap_err();
    let ledger_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(\
            SELECT 1 FROM sqlite_schema \
            WHERE type = 'table' AND name = '_sqlx_migrations'\
        )",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    assert!(error.to_string().contains("database schema is not ready"));
    assert!(!ledger_exists);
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
async fn system_settings_are_global_constrained_and_use_application_defaults() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;

    let settings: (i64, String, bool, String) = sqlx::query_as(
        "SELECT system_settings_id, terminal_shell_lifecycle, autostart_enabled, \
                file_icon_theme \
         FROM system_settings",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        settings,
        (1, "shell".to_owned(), false, "catppuccin_latte".to_owned(),)
    );

    assert_sql_rejected(
        &pool,
        "INSERT INTO system_settings (system_settings_id) VALUES (2)",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "UPDATE system_settings SET terminal_shell_lifecycle = 'unknown'",
    )
    .await;
    assert_sql_rejected(&pool, "UPDATE system_settings SET autostart_enabled = 2").await;
    assert_sql_rejected(
        &pool,
        "UPDATE system_settings SET file_icon_theme = 'catppuccin_mocha'",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "UPDATE system_settings SET terminal_shell_lifecycle = 'zellij'",
    )
    .await;
    assert_sql_rejected(&pool, "DELETE FROM system_settings").await;

    for stored in ["tmux", "herdr-core", "shell"] {
        sqlx::query("UPDATE system_settings SET terminal_shell_lifecycle = ?1")
            .bind(stored)
            .execute(&pool)
            .await
            .unwrap();
        let lifecycle: String =
            sqlx::query_scalar("SELECT terminal_shell_lifecycle FROM system_settings")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(lifecycle, stored);
    }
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
