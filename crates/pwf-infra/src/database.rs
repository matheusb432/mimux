use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::Context;
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
};

pub mod legacy_import;

const DATABASE_CONNECTIONS_MAX: u32 = 4;
const DATABASE_MIGRATION_CONNECTIONS_MAX: u32 = 1;
const DATABASE_WAIT_MAX: Duration = Duration::from_secs(5);

/// Where pwf-server kept its database, which the tasks module imports once.
pub fn legacy_database_path() -> anyhow::Result<PathBuf> {
    if let Some(path) = std::env::var_os("PWF_DATABASE_PATH").filter(|path| !path.is_empty()) {
        return Ok(path.into());
    }

    let base_directories = directories::BaseDirs::new()
        .context("resolving the platform local data directory for the pwf database")?;
    Ok(database_path_in(base_directories.data_local_dir()))
}

#[must_use]
pub fn database_path_in(root: &Path) -> PathBuf {
    root.join("pwf").join("pwf.sqlite3")
}

/// Core's catalog and the tasks catalog, whose triggers write core's replica tables, as one
/// migrator under core's ledger for a fresh database a test fixture or `SQLx`'s test harness
/// creates; mimux-migrator applies the same catalogs in production.
#[cfg(any(test, feature = "testing"))]
pub static FIXTURE_MIGRATOR: std::sync::LazyLock<sqlx::migrate::Migrator> =
    std::sync::LazyLock::new(|| {
        let core = sqlx::migrate!("../mimux-migrator/migrations");
        let tasks = sqlx::migrate!("../mimux-migrator/migrations_tasks");
        let core_version_max = core.iter().map(|migration| migration.version).max();
        let offset = core_version_max.unwrap_or(0);
        let migrations = core
            .iter()
            .cloned()
            .chain(tasks.iter().cloned().map(|mut migration| {
                migration.version += offset;
                migration
            }))
            .collect::<Vec<_>>();
        sqlx::migrate::Migrator {
            migrations: std::borrow::Cow::Owned(migrations),
            ..sqlx::migrate::Migrator::DEFAULT
        }
    });

/// Applies core's and the tasks catalog to a database a test creates.
#[cfg(any(test, feature = "testing"))]
pub async fn migrate_database(pool: &SqlitePool) -> anyhow::Result<()> {
    FIXTURE_MIGRATOR
        .run(pool)
        .await
        .context("applying the catalogs to a test database")
}

/// A database with core's and the tasks catalog applied, which lives as long as the returned
/// directory. Tests do not need durability, so its pool skips fsyncs.
#[cfg(any(test, feature = "testing"))]
pub async fn migrated_test_database() -> anyhow::Result<(SqlitePool, tempfile::TempDir)> {
    let directory = tempfile::tempdir().context("creating a test database directory")?;
    let path = directory.path().join("pwf.sqlite3");
    copy_migrated_database(&path).await?;
    let pool = SqlitePool::connect_with(test_connect_options(&path))
        .await
        .with_context(|| format!("opening the test database {}", path.display()))?;
    Ok((pool, directory))
}

/// Writes a database with core's and the tasks catalog applied at `path`, for a test that opens
/// it through production's pool options.
///
/// Applying every migration takes seconds, mostly in fsyncs, and nextest runs each test in its
/// own process, so the first test to need a catalog set migrates a template for it in the
/// temporary directory and every test copies that template.
#[cfg(any(test, feature = "testing"))]
pub async fn copy_migrated_database(path: &Path) -> anyhow::Result<()> {
    let template = migrated_template().await?;
    std::fs::copy(&template, path).with_context(|| {
        format!(
            "copying the migrated template {} to {}",
            template.display(),
            path.display()
        )
    })?;
    Ok(())
}

#[cfg(any(test, feature = "testing"))]
async fn migrated_template() -> anyhow::Result<PathBuf> {
    use std::hash::{DefaultHasher, Hash as _, Hasher as _};

    let mut catalogs = DefaultHasher::new();
    for migration in FIXTURE_MIGRATOR.iter() {
        migration.version.hash(&mut catalogs);
        migration.checksum.hash(&mut catalogs);
    }
    let directory = std::env::temp_dir();
    let template = directory.join(format!("pwf-migrated-{:016x}.sqlite3", catalogs.finish()));
    if template.exists() {
        return Ok(template);
    }
    // Concurrent first tests each migrate their own staging copy and rename it into place, so a
    // reader never sees a partly migrated template.
    let staging = tempfile::NamedTempFile::new_in(&directory)
        .with_context(|| format!("creating a template database in {}", directory.display()))?;
    let pool = SqlitePool::connect_with(test_connect_options(staging.path()))
        .await
        .context("opening the template database")?;
    migrate_database(&pool).await?;
    pool.close().await;
    staging
        .persist(&template)
        .with_context(|| format!("publishing the template database {}", template.display()))?;
    Ok(template)
}

#[cfg(any(test, feature = "testing"))]
fn test_connect_options(path: &Path) -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .filename(path)
        .foreign_keys(true)
        .synchronous(sqlx::sqlite::SqliteSynchronous::Off)
}

pub async fn build_pool(path: &Path) -> anyhow::Result<SqlitePool> {
    let options = connect_options(path).create_if_missing(true);
    connect_pool(path, options, DATABASE_CONNECTIONS_MAX).await
}

pub async fn build_migration_pool(path: &Path) -> anyhow::Result<SqlitePool> {
    let options = connect_options(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal);
    connect_pool(path, options, DATABASE_MIGRATION_CONNECTIONS_MAX).await
}

/// Opens an existing database without creating files or permitting writes.
pub async fn build_read_only_pool(path: &Path) -> anyhow::Result<SqlitePool> {
    anyhow::ensure!(
        !path.is_dir(),
        "unable to open database file: {} is a directory",
        path.display()
    );
    let options = connect_options(path).read_only(true);
    SqlitePoolOptions::new()
        .max_connections(DATABASE_MIGRATION_CONNECTIONS_MAX)
        .acquire_timeout(DATABASE_WAIT_MAX)
        .connect_with(options)
        .await
        .with_context(|| format!("opening database read-only at {}", path.display()))
}

fn connect_options(path: &Path) -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .filename(path)
        .foreign_keys(true)
        .busy_timeout(DATABASE_WAIT_MAX)
}

async fn connect_pool(
    path: &Path,
    options: SqliteConnectOptions,
    connections_max: u32,
) -> anyhow::Result<SqlitePool> {
    let parent = path
        .parent()
        .context("database path must have a parent directory")?;
    std::fs::create_dir_all(parent)
        .with_context(|| format!("creating database directory {}", parent.display()))?;

    tokio::time::timeout(DATABASE_WAIT_MAX, async {
        loop {
            let result = SqlitePoolOptions::new()
                .max_connections(connections_max)
                .acquire_timeout(DATABASE_WAIT_MAX)
                .connect_with(options.clone())
                .await;
            match result {
                Err(sqlx::Error::Database(error))
                    if matches!(error.code().as_deref(), Some("5" | "6")) =>
                {
                    // Concurrent first opens can contend while SQLite enables WAL.
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                result => return result,
            }
        }
    })
    .await
    .with_context(|| format!("database connection window elapsed at {}", path.display()))?
    .with_context(|| format!("connecting to database {}", path.display()))
}

#[cfg(test)]
mod tests {
    use sqlx::SqlitePool;

    use super::{build_migration_pool, build_pool, build_read_only_pool, migrate_database};

    #[tokio::test]
    async fn read_only_pool_does_not_create_a_missing_database_or_parent() {
        let directory = tempfile::tempdir().unwrap();
        let parent = directory.path().join("missing");
        let path = parent.join("pwf.sqlite3");

        assert!(build_read_only_pool(&path).await.is_err());
        assert!(!parent.exists());
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn pools_enable_foreign_keys_and_persist_wal_journal_mode() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("pwf.sqlite3");
        let migration_pool = build_migration_pool(&path).await.unwrap();
        migration_pool.close().await;
        let pool = build_pool(&path).await.unwrap();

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

    #[tokio::test]
    async fn migrated_schema_enforces_current_constraints() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        migrate_database(&pool).await.unwrap();
        sqlx::query("INSERT INTO tasks_project_settings (project_id, tasks_kind, tasks_path) VALUES ('FOO', 'directory', '/tasks/foo')")
            .execute(&pool).await.unwrap();
        assert!(
            sqlx::query("UPDATE tasks_project_settings SET project_id = 'lower'")
                .execute(&pool)
                .await
                .is_err()
        );
        sqlx::query("UPDATE tasks_project_settings SET obsidian_vault = '/notes'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(
            sqlx::query("UPDATE tasks_project_settings SET obsidian_vault = ' '")
                .execute(&pool)
                .await
                .is_err()
        );
        let snapshot_enabled: bool =
            sqlx::query_scalar("SELECT snapshot_enabled FROM tasks_project_settings")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert!(!snapshot_enabled);
        for statement in [
            "UPDATE tasks_project_settings SET snapshot_enabled = -1",
            "UPDATE tasks_project_settings SET snapshot_enabled = 2",
            "UPDATE tasks_project_settings SET snapshot_enabled = NULL",
            "UPDATE tasks_project_settings SET snapshot_enabled = 'true'",
            "UPDATE tasks_project_settings SET snapshot_enabled = 0.5",
        ] {
            assert!(
                sqlx::query(statement).execute(&pool).await.is_err(),
                "{statement}"
            );
        }
        for enabled in [true, false] {
            sqlx::query("UPDATE tasks_project_settings SET snapshot_enabled = ?")
                .bind(enabled)
                .execute(&pool)
                .await
                .unwrap();
            let stored: bool =
                sqlx::query_scalar("SELECT snapshot_enabled FROM tasks_project_settings")
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            assert_eq!(stored, enabled);
        }
    }

    #[tokio::test]
    async fn task_group_rows_stay_within_their_project_and_follow_its_id() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        migrate_database(&pool).await.unwrap();
        for statement in [
            "INSERT INTO tasks_project_settings (project_id, tasks_kind, tasks_path) VALUES ('FOO', 'directory', '/tasks/foo'), ('BAR', 'directory', '/tasks/bar')",
            "INSERT INTO tasks_task_groups (id, project_id, parent_id, name) VALUES (1, 'FOO', NULL, 'release_prep'), (2, 'FOO', 1, 'docs'), (3, 'BAR', NULL, 'other')",
            "INSERT INTO tasks_task_group_members (project_id, task_number, group_id) VALUES ('FOO', 1, 2)",
            "INSERT INTO tasks_task_fold_choices (project_id, task_number, followup) VALUES ('FOO', 1, 1)",
        ] {
            sqlx::query(statement).execute(&pool).await.unwrap();
        }
        for statement in [
            "INSERT INTO tasks_task_groups (project_id, name) VALUES ('FOO', 'Upper')",
            "INSERT INTO tasks_task_groups (project_id, name) VALUES ('FOO', '_lead')",
            "INSERT INTO tasks_task_groups (project_id, name) VALUES ('FOO', 'a__b')",
            "INSERT INTO tasks_task_groups (project_id, name) VALUES ('FOO', 'docs')",
            "UPDATE tasks_task_groups SET parent_id = 3 WHERE id = 2",
            "UPDATE tasks_task_groups SET parent_id = 1 WHERE id = 1",
            "INSERT INTO tasks_task_group_members (project_id, task_number, group_id) VALUES ('FOO', 2, 3)",
            "INSERT INTO tasks_task_group_members (project_id, task_number, group_id) VALUES ('FOO', 10000, 1)",
            "INSERT INTO tasks_task_fold_choices (project_id, task_number, followup) VALUES ('FOO', 2, 2)",
            "DELETE FROM tasks_task_groups WHERE id = 1",
        ] {
            assert!(
                sqlx::query(statement).execute(&pool).await.is_err(),
                "{statement}"
            );
        }
        sqlx::query(
            "UPDATE tasks_project_settings SET project_id = 'ZED' WHERE project_id = 'FOO'",
        )
        .execute(&pool)
        .await
        .unwrap();
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT project_id, task_number FROM tasks_task_group_members
             UNION ALL SELECT project_id, task_number FROM tasks_task_fold_choices",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(rows, [("ZED".into(), 1), ("ZED".into(), 1)]);
        let groups: Vec<String> =
            sqlx::query_scalar("SELECT project_id FROM tasks_task_groups ORDER BY id")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(groups, ["ZED", "ZED", "BAR"]);
        sqlx::query("DELETE FROM tasks_task_groups WHERE id = 2")
            .execute(&pool)
            .await
            .unwrap();
        let members: i64 = sqlx::query_scalar("SELECT count(*) FROM tasks_task_group_members")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(members, 0);
    }

    type SettingsRow = (String, String, Option<String>, bool, Option<i64>, String);
    type LegacyProjectRow = (
        String,
        String,
        Option<String>,
        String,
        String,
        Option<String>,
    );
    type GroupingRow = (String, Option<String>, Option<i64>, Option<bool>);

    /// A database at the tasks catalog's first migration holding two projects, one sourced and
    /// paused with a nested group, a member, a fold choice, and a pause record.
    async fn database_before_the_settings_migration() -> SqlitePool {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        let settings_version = super::FIXTURE_MIGRATOR
            .iter()
            .map(|migration| migration.version)
            .max()
            .unwrap();
        let before = sqlx::migrate::Migrator {
            migrations: std::borrow::Cow::Owned(
                super::FIXTURE_MIGRATOR
                    .iter()
                    .filter(|migration| migration.version < settings_version)
                    .cloned()
                    .collect(),
            ),
            ..sqlx::migrate::Migrator::DEFAULT
        };
        before.run(&pool).await.unwrap();
        for statement in [
            "INSERT INTO local_machine (name) VALUES ('tower')",
            "INSERT INTO replica_store (replica_store_id, incarnation, sync_rev, clock_hlc, applying) VALUES (1, 7, 0, 0, 1)",
            "INSERT INTO tasks_project_sources (id, kind, value) VALUES (1, 'directory', '~/projects/foo')",
            "INSERT INTO tasks_projects (id, project_source_id, title, tasks_kind, tasks_path, created_at, paused_at, obsidian_vault, snapshot_enabled, last_task_number, landing_mode) VALUES ('FOO', 1, 'Foo', 'directory', '~/tasks/foo', '2026-01-02T00:00:00.000Z', '2026-03-04T00:00:00.000Z', '~/notes', 1, 12, 'builtin')",
            "INSERT INTO tasks_projects (id, title, tasks_kind, tasks_path, created_at) VALUES ('BAR', 'Bar', 'directory', '/tasks/bar', '2026-01-03T00:00:00.000Z')",
            "INSERT INTO tasks_task_groups (id, project_id, parent_id, name) VALUES (1, 'FOO', NULL, 'release'), (2, 'FOO', 1, 'docs')",
            "INSERT INTO tasks_task_group_members (project_id, task_number, group_id) VALUES ('FOO', 3, 2)",
            "INSERT INTO tasks_task_fold_choices (project_id, task_number, followup) VALUES ('FOO', 3, 1)",
            "INSERT INTO replica_record (kind, key, version_hlc, version_machine, sync_rev, deleted) VALUES ('tasks.project_pause', 'FOO', 5, 'gus', 1, 0)",
        ] {
            sqlx::query(statement).execute(&pool).await.unwrap();
        }
        pool
    }

    #[tokio::test]
    async fn the_settings_migration_keeps_each_projects_settings_and_registration() {
        let pool = database_before_the_settings_migration().await;

        migrate_database(&pool).await.unwrap();

        let settings: Vec<SettingsRow> = sqlx::query_as(
            "SELECT project_id, tasks_path, obsidian_vault, snapshot_enabled, last_task_number, \
             landing_mode FROM tasks_project_settings ORDER BY project_id",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            settings,
            [
                (
                    "BAR".into(),
                    "/tasks/bar".into(),
                    None,
                    false,
                    None,
                    "off".into()
                ),
                (
                    "FOO".into(),
                    "~/tasks/foo".into(),
                    Some("~/notes".into()),
                    true,
                    Some(12),
                    "builtin".into()
                ),
            ]
        );
        let legacy: Vec<LegacyProjectRow> = sqlx::query_as(
            "SELECT project_id, title, source_directory, tasks_path, created_at, paused_at \
             FROM tasks_legacy_projects ORDER BY project_id",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            legacy,
            [
                (
                    "BAR".into(),
                    "Bar".into(),
                    None,
                    "/tasks/bar".into(),
                    "2026-01-03T00:00:00.000Z".into(),
                    None
                ),
                (
                    "FOO".into(),
                    "Foo".into(),
                    Some("~/projects/foo".into()),
                    "~/tasks/foo".into(),
                    "2026-01-02T00:00:00.000Z".into(),
                    Some("2026-03-04T00:00:00.000Z".into())
                ),
            ]
        );
        let pauses: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM replica_record WHERE kind = 'tasks.project_pause'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(pauses, 0);
    }

    #[tokio::test]
    async fn the_settings_migration_keeps_grouping_under_each_projects_settings() {
        let pool = database_before_the_settings_migration().await;

        migrate_database(&pool).await.unwrap();

        let grouping: Vec<GroupingRow> = sqlx::query_as(
            "SELECT task_group.name, parent.name, member.task_number, fold.followup \
             FROM tasks_task_groups AS task_group \
             LEFT JOIN tasks_task_groups AS parent ON parent.id = task_group.parent_id \
             LEFT JOIN tasks_task_group_members AS member ON member.group_id = task_group.id \
             LEFT JOIN tasks_task_fold_choices AS fold \
                 ON fold.project_id = member.project_id AND fold.task_number = member.task_number \
             ORDER BY task_group.name",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            grouping,
            [
                ("docs".into(), Some("release".into()), Some(3), Some(true)),
                ("release".into(), None, None, None),
            ]
        );
        sqlx::query("DELETE FROM tasks_project_settings WHERE project_id = 'FOO'")
            .execute(&pool)
            .await
            .unwrap();
        let remaining: i64 = sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM tasks_task_groups) \
                 + (SELECT count(*) FROM tasks_task_group_members) \
                 + (SELECT count(*) FROM tasks_task_fold_choices)",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(remaining, 0);
    }
}
