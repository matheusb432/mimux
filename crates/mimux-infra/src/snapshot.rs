use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context as _, bail, ensure};
use mimux_migrator::SnapshotSchema;
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
};

const SNAPSHOT_WAIT_MAX: Duration = Duration::from_secs(60);
const SQLITE_COMPANION_SUFFIXES: [&str; 3] = ["-wal", "-shm", "-journal"];

/// Each machine keeps its own pairing and push identity, its own active profile, and its tabs on
/// other hosts, which name them by this machine's SSH aliases. Agent threads stay, since each
/// names its owner, but the agent store's identity and its peers' cursors go: a database that
/// starts without them starts another incarnation, which its peers pull from the start.
const MACHINE_STATE_CLEAR_STATEMENTS: [&str; 8] = [
    "DELETE FROM pairing_grant",
    "DELETE FROM paired_device",
    "DELETE FROM push_subscription",
    "DELETE FROM push_vapid_key",
    "UPDATE profile_state SET active_profile_id = NULL",
    "DELETE FROM project_terminal_tab WHERE host IS NOT NULL",
    "DELETE FROM agent_store",
    "DELETE FROM agent_sync_peer",
];

const MACHINE_STATE_COPY_STATEMENTS: [&str; 6] = [
    "INSERT INTO main.paired_device (device_id, credential_hash, label, origin, created_at) \
     SELECT device_id, credential_hash, label, origin, created_at FROM live.paired_device",
    "INSERT INTO main.pairing_grant \
     (credential_hash, origin, expires_at, paired_device_id, paired_device_label) \
     SELECT credential_hash, origin, expires_at, paired_device_id, paired_device_label \
     FROM live.pairing_grant",
    "INSERT INTO main.push_subscription (endpoint, app_origin, p256dh, auth, created_at) \
     SELECT endpoint, app_origin, p256dh, auth, created_at FROM live.push_subscription",
    "INSERT INTO main.push_vapid_key (push_vapid_key_id, private_key, public_key) \
     SELECT push_vapid_key_id, private_key, public_key FROM live.push_vapid_key",
    "UPDATE main.profile_state SET active_profile_id = ( \
         SELECT live_state.active_profile_id FROM live.profile_state AS live_state \
         WHERE live_state.profile_state_id = 1 \
           AND live_state.active_profile_id IN (SELECT profile_id FROM main.profile) \
     ) \
     WHERE profile_state_id = 1",
    "INSERT INTO main.project_terminal_tab (project_id, host, session_name) \
     SELECT project_id, host, session_name FROM live.project_terminal_tab \
     WHERE host IS NOT NULL AND project_id IN (SELECT project_id FROM main.project)",
];

#[derive(Debug, Eq, PartialEq)]
pub struct StagedDatabaseSnapshot {
    pub snapshot_schema_version: i64,
    pub schema_version: i64,
}

pub async fn export_database_snapshot(database: &Path, snapshot: &Path) -> anyhow::Result<i64> {
    tokio::time::timeout(
        SNAPSHOT_WAIT_MAX,
        write_database_snapshot(database, snapshot),
    )
    .await
    .context("database snapshot window elapsed")?
}

pub async fn stage_database_snapshot(
    snapshot: &Path,
    staged: &Path,
    database: &Path,
) -> anyhow::Result<StagedDatabaseSnapshot> {
    tokio::time::timeout(
        SNAPSHOT_WAIT_MAX,
        migrate_staged_snapshot(snapshot, staged, database),
    )
    .await
    .context("database snapshot staging window elapsed")?
}

pub fn replace_database_file(staged: &Path, database: &Path) -> anyhow::Result<()> {
    for suffix in SQLITE_COMPANION_SUFFIXES {
        let companion = companion_path(database, suffix);
        match fs::remove_file(&companion) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| {
                    format!("removing stale database companion {}", companion.display())
                });
            }
        }
    }
    fs::rename(staged, database)
        .with_context(|| format!("moving the staged database to {}", database.display()))
}

async fn write_database_snapshot(database: &Path, snapshot: &Path) -> anyhow::Result<i64> {
    ensure!(
        database
            .try_exists()
            .with_context(|| format!("checking database {}", database.display()))?,
        "database does not exist: {}; start Mimux first",
        database.display()
    );
    let snapshot_text = snapshot
        .to_str()
        .with_context(|| format!("snapshot path is not valid UTF-8: {}", snapshot.display()))?;

    let live = connect(
        SqliteConnectOptions::new()
            .filename(database)
            .read_only(true),
    )
    .await?;
    let vacuum = sqlx::query("VACUUM INTO ?")
        .bind(snapshot_text)
        .execute(&live)
        .await;
    live.close().await;
    vacuum.with_context(|| format!("writing database snapshot {}", snapshot.display()))?;

    let snapshot_pool = open_single_file(snapshot).await?;
    let schema_version = strip_machine_state(&snapshot_pool).await;
    snapshot_pool.close().await;
    schema_version?.with_context(|| {
        format!(
            "database snapshot has no applied migrations: {}",
            snapshot.display()
        )
    })
}

async fn strip_machine_state(snapshot: &SqlitePool) -> anyhow::Result<Option<i64>> {
    let mut transaction = snapshot.begin().await?;
    for statement in MACHINE_STATE_CLEAR_STATEMENTS {
        sqlx::query(statement)
            .execute(&mut *transaction)
            .await
            .context("removing machine state from the snapshot")?;
    }
    transaction.commit().await?;
    applied_schema_version(snapshot).await
}

async fn migrate_staged_snapshot(
    snapshot: &Path,
    staged: &Path,
    database: &Path,
) -> anyhow::Result<StagedDatabaseSnapshot> {
    copy_file_new(snapshot, staged)
        .with_context(|| format!("copying database snapshot to {}", staged.display()))?;
    let staged_pool = open_single_file(staged).await?;
    let result = migrate_staged_database(&staged_pool, database).await;
    staged_pool.close().await;
    result
}

async fn migrate_staged_database(
    staged: &SqlitePool,
    database: &Path,
) -> anyhow::Result<StagedDatabaseSnapshot> {
    let snapshot_schema_version = match mimux_migrator::classify_snapshot_schema(staged)
        .await
        .context("classifying the staged database")?
    {
        SnapshotSchema::Current(version) | SnapshotSchema::Older(version) => version,
        SnapshotSchema::Newer => {
            bail!("snapshot schema is newer than this Mimux build; upgrade Mimux before importing")
        }
        SnapshotSchema::Diverged => {
            bail!("snapshot migrations diverge from this Mimux build's migration history")
        }
    };
    mimux_migrator::run_pending_migrations(staged)
        .await
        .context("migrating the staged database")?;
    if database
        .try_exists()
        .with_context(|| format!("checking database {}", database.display()))?
    {
        copy_machine_state(staged, database).await?;
    }

    let report: Vec<String> = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_all(staged)
        .await
        .context("checking the staged database integrity")?;
    let report = report.join("; ");
    ensure!(
        report == "ok",
        "staged database failed its integrity check: {report}"
    );
    Ok(StagedDatabaseSnapshot {
        snapshot_schema_version,
        schema_version: mimux_migrator::current_schema_version(),
    })
}

async fn copy_machine_state(staged: &SqlitePool, database: &Path) -> anyhow::Result<()> {
    let database_text = database
        .to_str()
        .with_context(|| format!("database path is not valid UTF-8: {}", database.display()))?;
    sqlx::query("ATTACH DATABASE ? AS live")
        .bind(database_text)
        .execute(staged)
        .await
        .with_context(|| format!("attaching the live database {}", database.display()))?;
    let copied = copy_attached_machine_state(staged).await;
    sqlx::query("DETACH DATABASE live")
        .execute(staged)
        .await
        .context("detaching the live database")?;
    copied.context("preserving the target's machine state; its schema must match this build")
}

async fn copy_attached_machine_state(staged: &SqlitePool) -> anyhow::Result<()> {
    let mut transaction = staged.begin().await?;
    for statement in MACHINE_STATE_COPY_STATEMENTS {
        sqlx::query(statement).execute(&mut *transaction).await?;
    }
    transaction.commit().await?;
    Ok(())
}

async fn applied_schema_version(connection: &SqlitePool) -> anyhow::Result<Option<i64>> {
    sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations WHERE success")
        .fetch_one(connection)
        .await
        .context("reading the applied schema version")
}

async fn open_single_file(path: &Path) -> anyhow::Result<SqlitePool> {
    connect(
        SqliteConnectOptions::new()
            .filename(path)
            .foreign_keys(true)
            .journal_mode(SqliteJournalMode::Delete),
    )
    .await
}

async fn connect(options: SqliteConnectOptions) -> anyhow::Result<SqlitePool> {
    let path = options.get_filename().to_path_buf();
    SqlitePoolOptions::new()
        .max_connections(1)
        .acquire_timeout(SNAPSHOT_WAIT_MAX)
        .connect_with(options.busy_timeout(SNAPSHOT_WAIT_MAX))
        .await
        .with_context(|| format!("opening database {}", path.display()))
}

fn copy_file_new(source_path: &Path, destination_path: &Path) -> io::Result<()> {
    let mut source = File::open(source_path)?;
    let mut destination = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination_path)?;
    io::copy(&mut source, &mut destination)?;
    destination.sync_all()
}

fn companion_path(database: &Path, suffix: &str) -> PathBuf {
    let mut path = database.as_os_str().to_os_string();
    path.push(suffix);
    path.into()
}
