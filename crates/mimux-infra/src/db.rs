use std::{
    ffi::OsString,
    fs::{File, OpenOptions, TryLockError},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::Context;
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
};

mod migrations;

pub use migrations::{check_database_ready, migrate_database};

const DATABASE_CONNECTIONS_MAX: u32 = 4;
const DATABASE_MIGRATION_CONNECTIONS_MAX: u32 = 1;
const DATABASE_WAIT_MAX: Duration = Duration::from_secs(5);
const DATABASE_MIGRATION_LOCK_WAIT_MAX: Duration = Duration::from_secs(10);
const DATABASE_MIGRATION_LOCK_RETRY: Duration = Duration::from_millis(50);

pub fn real_data_root() -> Option<PathBuf> {
    dirs::data_local_dir()
}

pub fn database_path_in(root: &Path) -> PathBuf {
    root.join("mimux").join("mimux.db")
}

pub fn database_path() -> anyhow::Result<PathBuf> {
    if let Some(path) = std::env::var_os("MIMUX_DATABASE_PATH").filter(|path| !path.is_empty()) {
        return Ok(path.into());
    }
    real_data_root()
        .map(|root| database_path_in(&root))
        .context("resolving the platform local data directory for the Mimux database")
}

pub async fn build_runtime_pool(path: &Path) -> anyhow::Result<SqlitePool> {
    connect_pool(
        path,
        connect_options(path).create_if_missing(false),
        DATABASE_CONNECTIONS_MAX,
        "runtime",
    )
    .await
}

pub async fn build_migration_pool(path: &Path) -> anyhow::Result<SqlitePool> {
    let parent = path
        .parent()
        .context("database path must have a parent directory")?;
    std::fs::create_dir_all(parent)
        .with_context(|| format!("creating database directory {}", parent.display()))?;

    connect_pool(
        path,
        connect_options(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal),
        DATABASE_MIGRATION_CONNECTIONS_MAX,
        "migration",
    )
    .await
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
    role: &str,
) -> anyhow::Result<SqlitePool> {
    SqlitePoolOptions::new()
        .max_connections(connections_max)
        .acquire_timeout(DATABASE_WAIT_MAX)
        .connect_with(options)
        .await
        .with_context(|| format!("connecting to {role} database {}", path.display()))
}

pub(super) async fn acquire_migration_lock(path: &Path) -> anyhow::Result<MigrationLock> {
    let lock_path = migration_lock_path(path);
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .with_context(|| format!("opening migration lock {}", lock_path.display()))?;
    let deadline = Instant::now() + DATABASE_MIGRATION_LOCK_WAIT_MAX;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(MigrationLock(file)),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                tokio::time::sleep(DATABASE_MIGRATION_LOCK_RETRY).await;
            }
            Err(TryLockError::WouldBlock) => {
                anyhow::bail!(
                    "migration lock {} was not available within {}s",
                    lock_path.display(),
                    DATABASE_MIGRATION_LOCK_WAIT_MAX.as_secs()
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

pub(super) struct MigrationLock(File);

impl Drop for MigrationLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}
