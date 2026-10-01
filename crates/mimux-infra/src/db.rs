use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::Context;
use sqlx::{
    Connection as _, SqliteConnection, SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
};

const DATABASE_CONNECTIONS_MAX: u32 = 4;
const DATABASE_MIGRATION_CONNECTIONS_MAX: u32 = 1;
const DATABASE_WAIT_MAX: Duration = Duration::from_secs(5);

#[must_use]
pub fn real_data_root() -> Option<PathBuf> {
    dirs::data_local_dir()
}

#[must_use]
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
    ensure_database_directory(path)?;
    let pool = connect_pool(
        path,
        connect_options(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal),
        DATABASE_CONNECTIONS_MAX,
        "runtime",
    )
    .await?;
    migrate_database(path, &pool).await?;
    check_database_ready(&pool).await?;
    Ok(pool)
}

/// Opens an existing database without creating or migrating it.
pub async fn connect_existing(path: &Path) -> anyhow::Result<SqliteConnection> {
    SqliteConnection::connect_with(&connect_options(path))
        .await
        .with_context(|| format!("opening existing database {}", path.display()))
}

pub async fn build_migration_pool(path: &Path) -> anyhow::Result<SqlitePool> {
    ensure_database_directory(path)?;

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

/// Applies the embedded migration catalog to an open database.
pub async fn migrate_database(path: &Path, pool: &SqlitePool) -> anyhow::Result<()> {
    mimux_migrator::migrate(path, pool).await
}

/// Verifies that an open database exactly matches the embedded migration catalog.
pub async fn check_database_ready(pool: &SqlitePool) -> anyhow::Result<()> {
    mimux_migrator::check_ready(pool).await
}

fn ensure_database_directory(path: &Path) -> anyhow::Result<()> {
    let parent = path
        .parent()
        .context("database path must have a parent directory")?;
    std::fs::create_dir_all(parent)
        .with_context(|| format!("creating database directory {}", parent.display()))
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
