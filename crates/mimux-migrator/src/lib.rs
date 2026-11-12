//! Embedded SQLite migration catalog and migration runner for Mimux.

use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs::{File, OpenOptions, TryLockError},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::Context as _;
use sqlx::SqlitePool;

// Include migration additions in compiler-cache inputs as well as Cargo's directory tracking.
const _: &str = env!("MIMUX_MIGRATION_INPUT_FINGERPRINT");
static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!();

const MIGRATION_WAIT_MAX: Duration = Duration::from_secs(10);
const MIGRATION_LOCK_WAIT_MAX: Duration = Duration::from_secs(10);
const MIGRATION_LOCK_RETRY: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, PartialEq, Eq)]
struct MigrationRecord {
    version: i64,
    description: String,
    success: bool,
    checksum: Vec<u8>,
}

/// Applies every pending migration while holding the per-database migration lock.
pub async fn migrate(path: &Path, pool: &SqlitePool) -> anyhow::Result<()> {
    let _lock = acquire_migration_lock(path).await?;
    tokio::time::timeout(MIGRATION_WAIT_MAX, MIGRATOR.run(pool))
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

/// Verifies that the database ledger exactly matches the embedded migration catalog.
pub async fn check_ready(pool: &SqlitePool) -> anyhow::Result<()> {
    if !migrations_table_exists(pool).await? {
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
    let expected = known_migrations()
        .map(|migration| MigrationRecord {
            version: migration.version,
            description: migration.description.to_owned(),
            success: true,
            checksum: migration.checksum.to_vec(),
        })
        .collect::<Vec<_>>();

    validate_migrations(&expected, &applied).map_err(database_not_ready)
}

#[must_use]
pub fn current_schema_version() -> i64 {
    known_migrations()
        .last()
        .map_or(0, |migration| migration.version)
}

pub async fn applied_schema_version(pool: &SqlitePool) -> anyhow::Result<Option<i64>> {
    Ok(applied_migrations(pool)
        .await?
        .last()
        .map(|migration| migration.version))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SnapshotSchema {
    Current(i64),
    Older(i64),
    Newer,
    Diverged,
}

pub async fn classify_snapshot_schema(pool: &SqlitePool) -> anyhow::Result<SnapshotSchema> {
    let applied = applied_migrations(pool).await?;
    let known = known_migrations().collect::<Vec<_>>();
    Ok(classify_schema(&applied, &known))
}

fn classify_schema(applied: &[AppliedMigration], known: &[KnownMigration<'_>]) -> SnapshotSchema {
    if applied.is_empty() {
        return SnapshotSchema::Diverged;
    }
    let known_version_max = known.last().map_or(i64::MIN, |migration| migration.version);
    for (index, applied_migration) in applied.iter().enumerate() {
        if applied_migration.version > known_version_max {
            return SnapshotSchema::Newer;
        }
        let Some(known_migration) = known.get(index) else {
            return SnapshotSchema::Diverged;
        };
        if !applied_migration.success
            || applied_migration.version != known_migration.version
            || applied_migration.checksum != known_migration.checksum
        {
            return SnapshotSchema::Diverged;
        }
    }
    let version = applied
        .last()
        .map_or(known_version_max, |migration| migration.version);
    if applied.len() == known.len() {
        SnapshotSchema::Current(version)
    } else {
        SnapshotSchema::Older(version)
    }
}

pub async fn run_pending_migrations(pool: &SqlitePool) -> anyhow::Result<()> {
    MIGRATOR
        .run(pool)
        .await
        .context("running database migrations")
}

#[derive(Debug)]
struct AppliedMigration {
    version: i64,
    checksum: Vec<u8>,
    success: bool,
}

async fn applied_migrations(pool: &SqlitePool) -> anyhow::Result<Vec<AppliedMigration>> {
    if !migrations_table_exists(pool).await? {
        return Ok(Vec::new());
    }
    let rows = sqlx::query_as::<_, (i64, Vec<u8>, bool)>(
        "SELECT version, checksum, success FROM _sqlx_migrations ORDER BY version",
    )
    .fetch_all(pool)
    .await
    .context("reading applied SQLx migrations")?;
    Ok(rows
        .into_iter()
        .map(|(version, checksum, success)| AppliedMigration {
            version,
            checksum,
            success,
        })
        .collect())
}

async fn migrations_table_exists(pool: &SqlitePool) -> anyhow::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(\
            SELECT 1 FROM sqlite_schema \
            WHERE type = 'table' AND name = '_sqlx_migrations'\
        )",
    )
    .fetch_one(pool)
    .await
    .context("checking the SQLx migration table")
}

struct KnownMigration<'migrator> {
    version: i64,
    description: &'migrator str,
    checksum: &'migrator [u8],
}

fn known_migrations() -> impl Iterator<Item = KnownMigration<'static>> {
    MIGRATOR
        .iter()
        .filter(|migration| !migration.migration_type.is_down_migration())
        .map(|migration| KnownMigration {
            version: migration.version,
            description: migration.description.as_ref(),
            checksum: migration.checksum.as_ref(),
        })
}

async fn acquire_migration_lock(path: &Path) -> anyhow::Result<MigrationLock> {
    let lock_path = migration_lock_path(path);
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .with_context(|| format!("opening migration lock {}", lock_path.display()))?;
    let deadline = Instant::now() + MIGRATION_LOCK_WAIT_MAX;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(MigrationLock(file)),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                tokio::time::sleep(MIGRATION_LOCK_RETRY).await;
            }
            Err(TryLockError::WouldBlock) => {
                anyhow::bail!(
                    "migration lock {} was not available within {}s",
                    lock_path.display(),
                    MIGRATION_LOCK_WAIT_MAX.as_secs()
                );
            }
            Err(TryLockError::Error(error)) => {
                return Err(error)
                    .with_context(|| format!("locking migrations at {}", lock_path.display()));
            }
        }
    }
}

fn migration_lock_path(path: &Path) -> PathBuf {
    let mut lock_name = path.as_os_str().to_owned();
    lock_name.push(OsString::from(".migration.lock"));
    PathBuf::from(lock_name)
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
    anyhow::anyhow!("database schema is not ready: {reason}")
}

struct MigrationLock(File);

impl Drop for MigrationLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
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
