use std::{collections::BTreeMap, path::Path, time::Duration};

use anyhow::Context as _;
use sqlx::SqlitePool;

use super::acquire_migration_lock;

pub(super) static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!();

const DATABASE_MIGRATION_WAIT_MAX: Duration = Duration::from_secs(10);
const DATABASE_READY_REMEDY: &str = "run `just backend migrate` before starting mimux-server";

#[derive(Debug, Clone, PartialEq, Eq)]
struct MigrationRecord {
    version: i64,
    description: String,
    success: bool,
    checksum: Vec<u8>,
}

pub async fn migrate_database(path: &Path, pool: &SqlitePool) -> anyhow::Result<()> {
    let _lock = acquire_migration_lock(path).await?;
    tokio::time::timeout(DATABASE_MIGRATION_WAIT_MAX, MIGRATOR.run(pool))
        .await
        .context("database migration window elapsed")?
        .context("running database migrations")?;
    let foreign_key_errors: Vec<(String, i64, String, i64)> =
        sqlx::query_as("PRAGMA foreign_key_check")
            .fetch_all(pool)
            .await
            .context("checking migrated database foreign keys")?;
    if !foreign_key_errors.is_empty() {
        anyhow::bail!(
            "migrated database has {} foreign-key violation(s)",
            foreign_key_errors.len()
        );
    }
    Ok(())
}

pub async fn check_database_ready(pool: &SqlitePool) -> anyhow::Result<()> {
    let table_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(\
            SELECT 1 FROM sqlite_schema \
            WHERE type = 'table' AND name = '_sqlx_migrations'\
        )",
    )
    .fetch_one(pool)
    .await
    .context("checking the SQLx migration table")?;
    if !table_exists {
        return Err(database_not_ready("the SQLx migration table is missing"));
    }

    let applied = sqlx::query_as::<_, (i64, String, bool, Vec<u8>)>(
        "SELECT version, description, success, checksum \
         FROM _sqlx_migrations ORDER BY version",
    )
    .fetch_all(pool)
    .await
    .context("reading applied SQLx migrations")?
    .into_iter()
    .map(
        |(version, description, success, checksum)| MigrationRecord {
            version,
            description,
            success,
            checksum,
        },
    )
    .collect::<Vec<_>>();
    let expected = MIGRATOR
        .iter()
        .filter(|migration| !migration.migration_type.is_down_migration())
        .map(|migration| MigrationRecord {
            version: migration.version,
            description: migration.description.to_string(),
            success: true,
            checksum: migration.checksum.to_vec(),
        })
        .collect::<Vec<_>>();

    validate_migrations(&expected, &applied).map_err(database_not_ready)
}

fn validate_migrations(
    expected: &[MigrationRecord],
    applied: &[MigrationRecord],
) -> Result<(), String> {
    let expected_by_version = expected
        .iter()
        .map(|migration| (migration.version, migration))
        .collect::<BTreeMap<_, _>>();
    let applied_by_version = applied
        .iter()
        .map(|migration| (migration.version, migration))
        .collect::<BTreeMap<_, _>>();

    for migration in applied {
        if !migration.success {
            return Err(format!("SQLx migration {} is dirty", migration.version));
        }
        if !expected_by_version.contains_key(&migration.version) {
            return Err(format!(
                "unknown SQLx migration {} is applied",
                migration.version
            ));
        }
    }
    for migration in expected {
        let Some(applied_migration) = applied_by_version.get(&migration.version) else {
            return Err(format!("SQLx migration {} is pending", migration.version));
        };
        if migration.description != applied_migration.description {
            return Err(format!(
                "SQLx migration {} description does not match",
                migration.version
            ));
        }
        if migration.checksum != applied_migration.checksum {
            return Err(format!(
                "SQLx migration {} checksum does not match",
                migration.version
            ));
        }
    }
    Ok(())
}

fn database_not_ready(reason: impl std::fmt::Display) -> anyhow::Error {
    anyhow::anyhow!("database schema is not ready: {reason}; {DATABASE_READY_REMEDY}")
}

#[cfg(test)]
mod tests {
    use super::{MigrationRecord, validate_migrations};

    #[test]
    fn migrations_accept_the_complete_matching_catalog() {
        let expected = [record(1, "initial schema", true, b"one")];
        let applied = [record(1, "initial schema", true, b"one")];

        assert_eq!(validate_migrations(&expected, &applied), Ok(()));
    }

    #[test]
    fn migrations_reject_pending_dirty_unknown_description_and_checksum_state() {
        let expected = [record(1, "initial schema", true, b"one")];
        assert_eq!(
            validate_migrations(&expected, &[]),
            Err("SQLx migration 1 is pending".to_owned())
        );
        assert_eq!(
            validate_migrations(&expected, &[record(1, "initial schema", false, b"one")]),
            Err("SQLx migration 1 is dirty".to_owned())
        );
        assert_eq!(
            validate_migrations(&expected, &[record(99, "unknown", true, b"unknown")]),
            Err("unknown SQLx migration 99 is applied".to_owned())
        );
        assert_eq!(
            validate_migrations(&expected, &[record(1, "renamed", true, b"one")]),
            Err("SQLx migration 1 description does not match".to_owned())
        );
        assert_eq!(
            validate_migrations(&expected, &[record(1, "initial schema", true, b"changed")]),
            Err("SQLx migration 1 checksum does not match".to_owned())
        );
    }

    fn record(version: i64, description: &str, success: bool, checksum: &[u8]) -> MigrationRecord {
        MigrationRecord {
            version,
            description: description.to_owned(),
            success,
            checksum: checksum.to_vec(),
        }
    }
}
