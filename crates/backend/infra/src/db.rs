use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::Context;
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
};

mod migrations;

pub const DATABASE_CONNECTIONS_MAX: u32 = 4;
pub const DATABASE_WAIT: Duration = Duration::from_secs(5);
pub const MIGRATION_WAIT: Duration = Duration::from_secs(10);

pub fn real_data_root() -> Option<PathBuf> {
    dirs::data_local_dir()
}

pub fn database_path_in(root: &Path) -> PathBuf {
    root.join("mimux")
        .join("mimux.db")
}

pub async fn build_pool(path: &Path) -> anyhow::Result<SqlitePool> {
    let parent = path
        .parent()
        .context("database path must have a parent directory")?;
    std::fs::create_dir_all(parent)
        .with_context(|| format!("creating database directory {}", parent.display()))?;

    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(DATABASE_WAIT);

    SqlitePoolOptions::new()
        .max_connections(DATABASE_CONNECTIONS_MAX)
        .acquire_timeout(DATABASE_WAIT)
        .connect_with(options)
        .await
        .with_context(|| format!("connecting to database {}", path.display()))
}

pub async fn migrate_database(pool: &SqlitePool) -> anyhow::Result<()> {
    tokio::time::timeout(MIGRATION_WAIT, migrations::MIGRATOR.run(pool))
        .await
        .context("database migrations timed out")?
        .context("applying database migrations")?;
    Ok(())
}
