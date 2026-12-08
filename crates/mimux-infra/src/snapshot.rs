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

/// Each machine keeps its own pairing and push identity, its paired devices' passcodes among it,
/// its LAN access, its own active profile, the events its browsers reported, and its tabs on other
/// machines. A snapshot names its machine's tabs by no machine, as they were before the database
/// recorded its machine's name, so they become the importing machine's tabs once its server names
/// them. Agent threads stay, since each names its owner, but the agent store's identity and its
/// peers' cursors go: a database that starts without them starts another incarnation, which its
/// peers pull from the start. The replica store goes first, which leaves its triggers inert while
/// the rest goes, and its records and peers go with it.
const MACHINE_STATE_CLEAR_STATEMENTS: [&str; 17] = [
    "DELETE FROM replica_store",
    "DELETE FROM replica_record",
    "DELETE FROM replica_peer",
    "DELETE FROM replica_parked",
    "DELETE FROM lan_configuration",
    "DELETE FROM pairing_grant",
    "DELETE FROM paired_device_passcode",
    "DELETE FROM paired_device",
    "DELETE FROM push_subscription",
    "DELETE FROM push_vapid_key",
    "DELETE FROM client_event",
    "UPDATE profile_state SET active_profile_id = NULL",
    "UPDATE project_terminal_tab SET host = NULL \
     WHERE host = (SELECT name FROM local_machine WHERE local_machine_id = 1)",
    "DELETE FROM project_terminal_tab WHERE host IS NOT NULL",
    "DELETE FROM local_machine",
    "DELETE FROM agent_store",
    "DELETE FROM agent_sync_peer",
];

/// The snapshot's profiles take this machine's ids for its profiles of the same shared ID, so that
/// a rename on either side keeps them, then for those of the same name, and the rest ids above
/// every id either side holds, so an id this machine keeps, such as its active profile or a
/// window's remembered one, names the same profile after the handoff or none.
/// Foreign keys stay deferred until commit while profile ids and memberships move.
const PROFILE_ID_KEEP_STATEMENTS: [&str; 10] = [
    "PRAGMA defer_foreign_keys = ON",
    "CREATE TEMP TABLE profile_id_map ( \
         snapshot_profile_id INTEGER PRIMARY KEY, \
         local_profile_id INTEGER NOT NULL UNIQUE \
     )",
    "INSERT INTO temp.profile_id_map (snapshot_profile_id, local_profile_id) \
     SELECT main_profile.profile_id, live_profile.profile_id \
     FROM main.profile AS main_profile \
     JOIN live.profile AS live_profile ON live_profile.shared_id = main_profile.shared_id",
    "INSERT INTO temp.profile_id_map (snapshot_profile_id, local_profile_id) \
     SELECT main_profile.profile_id, live_profile.profile_id \
     FROM main.profile AS main_profile \
     JOIN live.profile AS live_profile ON live_profile.name = main_profile.name \
     WHERE main_profile.profile_id NOT IN (SELECT snapshot_profile_id FROM temp.profile_id_map) \
       AND live_profile.profile_id NOT IN (SELECT local_profile_id FROM temp.profile_id_map)",
    "INSERT INTO temp.profile_id_map (snapshot_profile_id, local_profile_id) \
     SELECT profile_id, \
         max( \
             ifnull((SELECT max(profile_id) FROM main.profile), 0), \
             ifnull((SELECT max(profile_id) FROM live.profile), 0) \
         ) + row_number() OVER (ORDER BY profile_id) \
     FROM main.profile \
     WHERE profile_id NOT IN (SELECT snapshot_profile_id FROM temp.profile_id_map)",
    "UPDATE main.profile SET profile_id = -profile_id",
    "UPDATE main.profile_project SET profile_id = -profile_id",
    "UPDATE main.profile SET profile_id = ( \
         SELECT local_profile_id FROM temp.profile_id_map \
         WHERE snapshot_profile_id = -profile.profile_id \
     )",
    "UPDATE main.profile_project SET profile_id = ( \
         SELECT local_profile_id FROM temp.profile_id_map \
         WHERE snapshot_profile_id = -profile_project.profile_id \
     )",
    "DROP TABLE temp.profile_id_map",
];

/// The target keeps its machine state, paired devices and their passcodes among it. It keeps its
/// workspace store too, marked to restamp every record but its devices and their passcodes when
/// its server starts, so the snapshot's workspace replaces the one its peers hold and the records
/// the snapshot lacks reach them as tombstones, while a device keeps its version and a revocation
/// still on its way from a peer stands; the store comes last, since its triggers stamp writes once
/// it exists.
const MACHINE_STATE_COPY_STATEMENTS: [&str; 13] = [
    "INSERT INTO main.paired_device (device_id, credential_hash, label, origin, created_at) \
     SELECT device_id, credential_hash, label, origin, created_at FROM live.paired_device",
    "INSERT INTO main.paired_device_passcode \
     (device_id, passcode_salt, passcode_hash, unlock_key, changed_at) \
     SELECT device_id, passcode_salt, passcode_hash, unlock_key, changed_at \
     FROM live.paired_device_passcode",
    "INSERT INTO main.pairing_grant \
     (credential_hash, origin, expires_at, paired_device_id, paired_device_label, \
      passcode_salt, passcode_hash, unlock_key) \
     SELECT credential_hash, origin, expires_at, paired_device_id, paired_device_label, \
         passcode_salt, passcode_hash, unlock_key \
     FROM live.pairing_grant",
    "INSERT INTO main.push_subscription (endpoint, app_origin, p256dh, auth, created_at) \
     SELECT endpoint, app_origin, p256dh, auth, created_at FROM live.push_subscription",
    "INSERT INTO main.push_vapid_key (push_vapid_key_id, private_key, public_key) \
     SELECT push_vapid_key_id, private_key, public_key FROM live.push_vapid_key",
    "INSERT INTO main.client_event \
     (client_event_id, device_id, event_key, occurred_at_unix_ms, received_at_unix_ms, \
      page_visible, gateway, kind, detail) \
     SELECT client_event_id, device_id, event_key, occurred_at_unix_ms, received_at_unix_ms, \
         page_visible, gateway, kind, detail \
     FROM live.client_event",
    "UPDATE main.profile_state SET active_profile_id = ( \
         SELECT live_state.active_profile_id FROM live.profile_state AS live_state \
         WHERE live_state.profile_state_id = 1 \
           AND live_state.active_profile_id IN (SELECT profile_id FROM main.profile) \
     ) \
     WHERE profile_state_id = 1",
    // This machine's tabs on other machines follow the snapshot's tabs of their project.
    "INSERT INTO main.project_terminal_tab (project_id, host, session_name, position) \
     SELECT live_tab.project_id, live_tab.host, live_tab.session_name, \
         ifnull(( \
             SELECT max(main_tab.position) + 1 FROM main.project_terminal_tab AS main_tab \
             WHERE main_tab.project_id = live_tab.project_id \
         ), 0) \
         + row_number() OVER (PARTITION BY live_tab.project_id ORDER BY live_tab.position) - 1 \
     FROM live.project_terminal_tab AS live_tab \
     WHERE live_tab.host IS NOT NULL \
       AND live_tab.host IS NOT ( \
           SELECT name FROM live.local_machine WHERE local_machine_id = 1 \
       ) \
       AND live_tab.project_id IN (SELECT project_id FROM main.project)",
    "INSERT INTO main.lan_configuration (singleton, enabled, port) \
     SELECT singleton, enabled, port FROM live.lan_configuration",
    "INSERT INTO main.replica_record \
     (kind, key, version_hlc, version_machine, sync_rev, deleted) \
     SELECT kind, key, version_hlc, version_machine, sync_rev, deleted \
     FROM live.replica_record",
    "INSERT INTO main.replica_peer (peer_machine, incarnation, sync_rev, joined_at, synced_at) \
     SELECT peer_machine, incarnation, sync_rev, joined_at, synced_at FROM live.replica_peer",
    "INSERT INTO main.replica_parked \
     (kind, key, version_hlc, version_machine, value, reason, parked_at) \
     SELECT kind, key, version_hlc, version_machine, value, reason, parked_at \
     FROM live.replica_parked",
    "INSERT INTO main.replica_store \
     (replica_store_id, incarnation, sync_rev, clock_hlc, restamp) \
     SELECT replica_store_id, incarnation, sync_rev, clock_hlc, 1 FROM live.replica_store",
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

/// Opens the database an import replaces, when there is one, to read what the import keeps.
pub async fn open_replaced_database(database: &Path) -> anyhow::Result<Option<SqlitePool>> {
    if !database
        .try_exists()
        .with_context(|| format!("checking database {}", database.display()))?
    {
        return Ok(None);
    }
    connect(
        SqliteConnectOptions::new()
            .filename(database)
            .read_only(true),
    )
    .await
    .map(Some)
}

/// Opens a staged import to adjust it before it replaces the database.
pub async fn open_staged_database(staged: &Path) -> anyhow::Result<SqlitePool> {
    open_single_file(staged).await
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
    // The deleted rows stay in the file's free pages, passcode hashes and pairing grants among
    // them, until the file is rebuilt.
    sqlx::query("VACUUM")
        .execute(snapshot)
        .await
        .context("rebuilding the snapshot without the removed machine state")?;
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
    for statement in PROFILE_ID_KEEP_STATEMENTS
        .into_iter()
        .chain(MACHINE_STATE_COPY_STATEMENTS)
    {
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
