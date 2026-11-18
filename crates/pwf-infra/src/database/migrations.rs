//! Embedded migrations with serialized execution and exact ledger validation.

use std::time::Duration;

use anyhow::{Context as _, ensure};
use sqlx::{SqliteConnection, SqlitePool};

pub(crate) static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!();
const DATABASE_MIGRATION_WAIT_MAX: Duration = Duration::from_secs(10);

#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
struct MigrationRecord {
    version: i64,
    description: String,
    success: bool,
    checksum: Vec<u8>,
}

#[derive(Debug)]
pub enum MigrationCompatibility {
    Compatible { pending: usize },
    Incompatible { reason: String },
}

pub async fn migrate_database(pool: &SqlitePool) -> anyhow::Result<()> {
    tokio::time::timeout(DATABASE_MIGRATION_WAIT_MAX, async {
        // SQLx's SQLite migration lock is a no-op; acquire the writer before reading the ledger.
        let mut transaction = pool.begin_with("BEGIN IMMEDIATE").await?;
        let applied = read_migrations(&mut transaction).await?;
        validate_prefix(&expected_migrations(), &applied)?;
        MIGRATOR.run(&mut *transaction).await?;
        let violations = sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&mut *transaction)
            .await?;
        ensure!(
            violations.is_empty(),
            "database migration violated foreign keys"
        );
        transaction.commit().await?;
        anyhow::Ok(())
    })
    .await
    .context("database migration window elapsed")?
    .context("running database migrations")
}

pub async fn check_database_ready(pool: &SqlitePool) -> anyhow::Result<()> {
    let pending = match check_database_compatible(pool).await? {
        MigrationCompatibility::Compatible { pending } => pending,
        MigrationCompatibility::Incompatible { reason } => anyhow::bail!(reason),
    };
    ensure!(
        pending == 0,
        "database schema is not ready: migrations are pending"
    );
    Ok(())
}

/// Inspects ledger compatibility without applying migrations; I/O failures remain errors.
pub async fn check_database_compatible(
    pool: &SqlitePool,
) -> anyhow::Result<MigrationCompatibility> {
    let applied = read_migrations(&mut *pool.acquire().await?).await?;
    let expected = expected_migrations();
    Ok(match validate_prefix(&expected, &applied) {
        Ok(()) => MigrationCompatibility::Compatible {
            pending: expected.len() - applied.len(),
        },
        Err(error) => MigrationCompatibility::Incompatible {
            reason: error.to_string(),
        },
    })
}

pub(crate) async fn applied_schema_version(pool: &SqlitePool) -> anyhow::Result<Option<i64>> {
    Ok(read_migrations(&mut *pool.acquire().await?)
        .await?
        .into_iter()
        .map(|migration| migration.version)
        .max())
}

async fn read_migrations(
    connection: &mut SqliteConnection,
) -> anyhow::Result<Vec<MigrationRecord>> {
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = '_sqlx_migrations')",
    ).fetch_one(&mut *connection).await?;
    if !exists {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_as(
        "SELECT version, description, success, checksum FROM _sqlx_migrations ORDER BY version",
    )
    .fetch_all(connection)
    .await?)
}

fn expected_migrations() -> Vec<MigrationRecord> {
    MIGRATOR
        .iter()
        .map(|migration| MigrationRecord {
            version: migration.version,
            description: migration.description.to_string(),
            success: true,
            checksum: migration.checksum.to_vec(),
        })
        .collect()
}

fn validate_prefix(
    expected: &[MigrationRecord],
    applied: &[MigrationRecord],
) -> anyhow::Result<()> {
    for (index, actual) in applied.iter().enumerate() {
        ensure!(actual.success, "SQLx migration {} is dirty", actual.version);
        let expected = expected
            .get(index)
            .context("unknown SQLx migration is applied")?;
        ensure!(
            actual.version == expected.version,
            "SQLx migration {} is not the expected version {}",
            actual.version,
            expected.version
        );
        ensure!(
            actual.description == expected.description,
            "SQLx migration {} description does not match",
            actual.version
        );
        ensure!(
            actual.checksum == expected.checksum,
            "SQLx migration {} checksum does not match",
            actual.version
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn readiness_is_read_only_and_migration_is_idempotent() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        assert!(check_database_ready(&pool).await.is_err());
        let tables: i64 =
            sqlx::query_scalar("SELECT count(*) FROM sqlite_schema WHERE type = 'table'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(tables, 0);
        migrate_database(&pool).await.unwrap();
        migrate_database(&pool).await.unwrap();
        check_database_ready(&pool).await.unwrap();
        let receipts_exist: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name = 'task_mutation_requests')",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(!receipts_exist);
        let versions =
            sqlx::query_scalar::<_, i64>("SELECT version FROM _sqlx_migrations ORDER BY version")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(
            versions,
            MIGRATOR
                .iter()
                .map(|migration| migration.version)
                .collect::<Vec<_>>()
        );
    }

    #[tokio::test]
    async fn task_sequence_upgrade_preserves_projects_and_enforces_its_range() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        MIGRATOR.run_to(1, &pool).await.unwrap();
        sqlx::query("INSERT INTO projects (id, title, tasks_kind, tasks_path) VALUES ('FOO', 'foo', 'directory', '/tasks/foo')").execute(&pool).await.unwrap();
        migrate_database(&pool).await.unwrap();
        let row: (String, Option<i64>) =
            sqlx::query_as("SELECT title, last_task_number FROM projects WHERE id = 'FOO'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(row, ("foo".into(), None));
        for number in [-1, 10000] {
            assert!(
                sqlx::query("UPDATE projects SET last_task_number = ? WHERE id = 'FOO'")
                    .bind(number)
                    .execute(&pool)
                    .await
                    .is_err()
            );
        }
        sqlx::query("UPDATE projects SET last_task_number = 9999 WHERE id = 'FOO'")
            .execute(&pool)
            .await
            .unwrap();
        migrate_database(&pool).await.unwrap();
        let number: i64 =
            sqlx::query_scalar("SELECT last_task_number FROM projects WHERE id = 'FOO'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(number, 9999);
    }

    #[tokio::test]
    async fn landing_upgrade_keeps_replica_entries_and_starts_every_project_off() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        MIGRATOR.run_to(7, &pool).await.unwrap();
        for statement in [
            "INSERT INTO projects (id, title, tasks_kind, tasks_path) VALUES ('FOO', 'foo', 'directory', '/tasks/foo')",
            "INSERT INTO replica_entries (collection, resource_key, value, version_clock, version_origin) VALUES ('project_snapshot', 'FOO', 'true', 42, 'tower'), ('project_pause', 'BAR', NULL, 0, NULL)",
        ] {
            sqlx::query(statement).execute(&pool).await.unwrap();
        }
        let entries_query = "SELECT json_array(collection, resource_key, value, version_clock, version_origin) FROM replica_entries ORDER BY collection, resource_key";
        let entries_before = sqlx::query_scalar::<_, String>(entries_query)
            .fetch_all(&pool)
            .await
            .unwrap();
        migrate_database(&pool).await.unwrap();
        let entries_after = sqlx::query_scalar::<_, String>(entries_query)
            .fetch_all(&pool)
            .await
            .unwrap();
        assert_eq!(entries_after, entries_before);
        let landing: (String, Option<String>) =
            sqlx::query_as("SELECT landing_mode, landing_command FROM projects WHERE id = 'FOO'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(landing, ("off".to_string(), None));
        for statement in [
            "UPDATE projects SET landing_mode = 'merge'",
            "UPDATE projects SET landing_mode = 'command'",
            "UPDATE projects SET landing_command = 'just land'",
            "UPDATE projects SET landing_mode = 'command', landing_command = ' '",
            "INSERT INTO replica_entries (collection, resource_key, value, version_clock) VALUES ('project_landings', 'FOO', NULL, 1)",
        ] {
            assert!(
                sqlx::query(statement).execute(&pool).await.is_err(),
                "{statement}"
            );
        }
        for statement in [
            "UPDATE projects SET landing_mode = 'command', landing_command = 'just land'",
            "UPDATE projects SET landing_mode = 'builtin', landing_command = NULL",
            "INSERT INTO replica_entries (collection, resource_key, value, version_clock) VALUES ('project_landing', 'FOO', '{\"mode\":\"builtin\"}', 1)",
        ] {
            sqlx::query(statement).execute(&pool).await.unwrap();
        }
        check_database_ready(&pool).await.unwrap();
    }

    #[tokio::test]
    async fn migrated_schema_matches_snapshot() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        migrate_database(&pool).await.unwrap();
        let statements: Vec<String> = sqlx::query_scalar("SELECT sql FROM sqlite_schema WHERE sql IS NOT NULL AND name != '_sqlx_migrations' ORDER BY type, name").fetch_all(&pool).await.unwrap();
        let actual = statements
            .into_iter()
            .map(|sql| format!("{sql};"))
            .collect::<Vec<_>>()
            .join("\n\n")
            + "\n";
        assert_eq!(actual, include_str!("../../schema.sql"));
    }

    #[tokio::test]
    async fn initial_schema_is_a_compatible_pending_upgrade() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        MIGRATOR.run_to(0, &pool).await.unwrap();

        assert!(matches!(
            check_database_compatible(&pool).await.unwrap(),
            MigrationCompatibility::Compatible { pending: 8 }
        ));
        assert!(check_database_ready(&pool).await.is_err());
        let versions = read_migrations(&mut pool.acquire().await.unwrap())
            .await
            .unwrap();
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].version, 0);
    }

    #[tokio::test]
    async fn invalid_ledger_is_rejected_without_repair() {
        for statement in [
            "UPDATE _sqlx_migrations SET version = 99 WHERE version = 0",
            "UPDATE _sqlx_migrations SET success = false",
            "UPDATE _sqlx_migrations SET checksum = X'00'",
            "UPDATE _sqlx_migrations SET description = 'changed'",
        ] {
            let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
            migrate_database(&pool).await.unwrap();
            sqlx::query(statement).execute(&pool).await.unwrap();
            let before = read_migrations(&mut pool.acquire().await.unwrap())
                .await
                .unwrap();
            assert!(migrate_database(&pool).await.is_err());
            assert!(check_database_ready(&pool).await.is_err());
            let after = read_migrations(&mut pool.acquire().await.unwrap())
                .await
                .unwrap();
            assert_eq!(after, before);
        }
    }

    #[test]
    fn prefix_rejects_holes_duplicates_and_reordering() {
        let record = |version| MigrationRecord {
            version,
            description: "migration".into(),
            success: true,
            checksum: vec![1],
        };
        let expected = [record(0), record(1), record(2)];
        assert!(validate_prefix(&expected, &[record(0)]).is_ok());
        assert!(validate_prefix(&expected, &[record(0), record(2)]).is_err());
        assert!(validate_prefix(&expected, &[record(0), record(0)]).is_err());
        assert!(validate_prefix(&expected, &[record(1), record(0)]).is_err());
    }

    #[tokio::test]
    async fn failed_bootstrap_rolls_back_schema_and_ledger() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query("CREATE TABLE projects (marker TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        assert!(migrate_database(&pool).await.is_err());
        let tables = sqlx::query_scalar::<_, String>(
            "SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(tables, ["projects"]);
    }
}
