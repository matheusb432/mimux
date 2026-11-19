//! Imports pwf-server's own database, `pwf.sqlite3`, into the tasks module's tables the first time
//! the tasks module starts beside it.
//!
//! The replicated rows keep the versions pwf's replication gave them, as `tasks.*` records of the
//! replica layer; rows pwf never versioned take a version when the replica store next opens. The
//! legacy file stays beside its directory as `pwf.sqlite3.imported` for rollback.
//!
//! Each legacy project's settings move to the module's settings table, and its title, source,
//! and pause wait in `tasks_legacy_projects` for mimux-server to register in core's project list.

use std::path::{Path, PathBuf};

use sqlx::{Connection as _, SqliteConnection, SqlitePool, sqlite::SqliteConnectOptions};

/// The last migration of the frozen pwf-server release whose schema this import reads.
pub const LEGACY_SCHEMA_VERSION: i64 = 8;
/// The suffix the legacy database files take once imported.
pub const IMPORTED_SUFFIX: &str = ".imported";
const IMPORTED_COPIES_MAX: u32 = 16;
const LEGACY_WAIT_MAX: std::time::Duration = std::time::Duration::from_secs(5);

/// Each tasks table, its columns, and the legacy rows it takes, parents first.
const LEGACY_TABLES: [(&str, &str, &str); 6] = [
    (
        "tasks_project_settings",
        "project_id, tasks_kind, tasks_path, obsidian_vault, snapshot_enabled, last_task_number, \
         landing_mode, landing_command",
        "SELECT id, tasks_kind, tasks_path, obsidian_vault, snapshot_enabled, last_task_number, \
         landing_mode, landing_command FROM legacy.projects",
    ),
    (
        "tasks_task_groups",
        "id, project_id, parent_id, name, created_at",
        "SELECT id, project_id, parent_id, name, created_at FROM legacy.task_groups",
    ),
    (
        "tasks_task_group_members",
        "project_id, task_number, group_id",
        "SELECT project_id, task_number, group_id FROM legacy.task_group_members",
    ),
    (
        "tasks_task_fold_choices",
        "project_id, task_number, followup",
        "SELECT project_id, task_number, followup FROM legacy.task_fold_choices",
    ),
    (
        "tasks_task_changes",
        "seq, task_id, kind, status, revision, origin, box_name, request_id, recorded_at",
        "SELECT seq, task_id, kind, status, revision, origin, box_name, request_id, recorded_at \
         FROM legacy.task_changes",
    ),
    (
        "tasks_task_requests",
        "request_id, fingerprint, task_id, task_title, task_status, recorded_at",
        "SELECT request_id, fingerprint, task_id, task_title, task_status, recorded_at \
         FROM legacy.task_requests",
    ),
];

/// What core needs to register each legacy project, which mimux-server's startup registration
/// reads; the project's settings rows count among the imported rows.
const LEGACY_PROJECTS: &str = "\
    INSERT INTO tasks_legacy_projects \
        (project_id, title, source_directory, tasks_path, created_at, paused_at) \
    SELECT project.id, project.title, source.value, project.tasks_path, project.created_at, \
        project.paused_at \
    FROM legacy.projects AS project \
    LEFT JOIN legacy.project_sources AS source ON source.id = project.project_source_id \
    ON CONFLICT (project_id) DO NOTHING";

/// What the import found of pwf-server's database.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegacyImport {
    /// No legacy database: a new box, or one whose database is already imported.
    Absent,
    /// The legacy rows now live in the tasks tables, and `versions` of them kept the versions
    /// pwf's replication gave them.
    Imported { rows: u64, versions: u64 },
    /// The tasks tables already held rows, as an earlier start that copied them but stopped
    /// before renaming the legacy file left them; the file was only renamed.
    Renamed,
}

#[derive(Debug, thiserror::Error)]
pub enum LegacyImportError {
    #[error(
        "{path} is at pwf migration {found:?}; only the frozen pwf-server release's migration {LEGACY_SCHEMA_VERSION} imports"
    )]
    SchemaVersion { path: PathBuf, found: Option<i64> },
    #[error("the legacy database {path} could not be read")]
    Read {
        path: PathBuf,
        #[source]
        source: sqlx::Error,
    },
    #[error("copying {path} into the tasks tables failed; the tasks tables are unchanged")]
    Copy {
        path: PathBuf,
        #[source]
        source: sqlx::Error,
    },
    #[error("the imported legacy database {path} could not be renamed")]
    Rename {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// Copies the legacy database at `legacy_path` into the tasks tables of `pool`'s database in
/// one transaction, then renames it and its WAL files with [`IMPORTED_SUFFIX`].
///
/// The caller owns pwf's local endpoint, so no pwf-server writes the legacy file meanwhile.
///
/// # Errors
///
/// Refuses a legacy database at any migration other than [`LEGACY_SCHEMA_VERSION`], and leaves
/// the tasks tables unchanged when the copy fails.
pub async fn import_legacy_database(
    pool: &SqlitePool,
    legacy_path: &Path,
) -> Result<LegacyImport, LegacyImportError> {
    if !legacy_path.exists() {
        return Ok(LegacyImport::Absent);
    }
    checkpoint_legacy_database(legacy_path).await?;
    let copy_error = |source| LegacyImportError::Copy {
        path: legacy_path.to_path_buf(),
        source,
    };
    let mut connection = pool.acquire().await.map_err(copy_error)?;
    let outcome = if has_imported(&mut connection).await.map_err(copy_error)? {
        LegacyImport::Renamed
    } else {
        sqlx::query("ATTACH DATABASE ?1 AS legacy")
            .bind(legacy_path.to_string_lossy().into_owned())
            .execute(&mut *connection)
            .await
            .map_err(copy_error)?;
        let copied = copy_legacy_database(&mut connection).await;
        let detached = sqlx::query("DETACH DATABASE legacy")
            .execute(&mut *connection)
            .await;
        let (rows, versions) = copied.map_err(copy_error)?;
        detached.map_err(copy_error)?;
        LegacyImport::Imported { rows, versions }
    };
    drop(connection);
    rename_imported_files(legacy_path)?;
    Ok(outcome)
}

/// Checks the legacy ledger and folds its WAL into the main file, so the renamed copy stands
/// alone.
async fn checkpoint_legacy_database(legacy_path: &Path) -> Result<(), LegacyImportError> {
    let read_error = |source| LegacyImportError::Read {
        path: legacy_path.to_path_buf(),
        source,
    };
    let mut legacy = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(legacy_path)
            .busy_timeout(LEGACY_WAIT_MAX),
    )
    .await
    .map_err(read_error)?;
    let ledger: (Option<i64>, i64) =
        sqlx::query_as("SELECT max(version), count(*) FROM _sqlx_migrations WHERE success")
            .fetch_one(&mut legacy)
            .await
            .map_err(read_error)?;
    if ledger != (Some(LEGACY_SCHEMA_VERSION), LEGACY_SCHEMA_VERSION + 1) {
        return Err(LegacyImportError::SchemaVersion {
            path: legacy_path.to_path_buf(),
            found: ledger.0,
        });
    }
    sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(&mut legacy)
        .await
        .map_err(read_error)?;
    legacy.close().await.map_err(read_error)
}

async fn has_imported(connection: &mut SqliteConnection) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM tasks_project_settings) \
         OR EXISTS (SELECT 1 FROM tasks_task_changes)",
    )
    .fetch_one(connection)
    .await
}

/// Copies every legacy row and each replicated row's version, leaving the replica layer's
/// triggers unstamped meanwhile, and returns how many rows and versions it copied.
async fn copy_legacy_database(
    connection: &mut SqliteConnection,
) -> Result<(u64, u64), sqlx::Error> {
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("PRAGMA defer_foreign_keys = ON")
        .execute(&mut *transaction)
        .await?;
    let applying: Option<bool> = sqlx::query_scalar("SELECT applying = 1 FROM replica_store")
        .fetch_optional(&mut *transaction)
        .await?;
    sqlx::query("UPDATE replica_store SET applying = 1")
        .execute(&mut *transaction)
        .await?;
    let mut rows = 0;
    for (table, columns, select) in LEGACY_TABLES {
        // Every name is one of this module's constants.
        rows += sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO {table} ({columns}) {select}"
        )))
        .execute(&mut *transaction)
        .await?
        .rows_affected();
    }
    sqlx::query(LEGACY_PROJECTS)
        .execute(&mut *transaction)
        .await?;
    // pwf versioned each write as a clock reading and its box's name, the same as the replica
    // layer; rows from before replication carry no box and take a version when the store opens.
    // Pause is core's now, so pwf's pause records stay behind.
    let versions = sqlx::query(
        "INSERT INTO replica_record (kind, key, version_hlc, version_machine, sync_rev, deleted) \
         SELECT 'tasks.' || entry.collection, entry.resource_key, entry.version_clock, \
             entry.version_origin, \
             max(ifnull((SELECT max(sync_rev) FROM replica_record), 0), \
                 ifnull((SELECT sync_rev FROM replica_store), 0)) \
                 + row_number() OVER (ORDER BY entry.collection, entry.resource_key), \
             entry.value IS NULL \
         FROM legacy.replica_entries AS entry \
         WHERE entry.version_clock > 0 AND entry.version_origin IS NOT NULL \
             AND entry.collection <> 'project_pause' \
         ORDER BY entry.collection, entry.resource_key \
         ON CONFLICT (kind, key) DO NOTHING",
    )
    .execute(&mut *transaction)
    .await?
    .rows_affected();
    sqlx::query(
        "UPDATE replica_store SET \
             sync_rev = max(sync_rev, ifnull((SELECT max(sync_rev) FROM replica_record), 0)), \
             clock_hlc = max(clock_hlc, ifnull((SELECT max(version_hlc) FROM replica_record), 0))",
    )
    .execute(&mut *transaction)
    .await?;
    if let Some(applying) = applying {
        sqlx::query("UPDATE replica_store SET applying = ?1")
            .bind(applying)
            .execute(&mut *transaction)
            .await?;
    }
    transaction.commit().await?;
    Ok((rows, versions))
}

fn rename_imported_files(legacy_path: &Path) -> Result<(), LegacyImportError> {
    let imported = unused_imported_path(legacy_path)?;
    for suffix in ["", "-wal", "-shm"] {
        let from = with_suffix(legacy_path, suffix);
        if !from.exists() {
            continue;
        }
        std::fs::rename(&from, with_suffix(&imported, suffix)).map_err(|source| {
            LegacyImportError::Rename {
                path: from.clone(),
                source,
            }
        })?;
    }
    Ok(())
}

fn unused_imported_path(legacy_path: &Path) -> Result<PathBuf, LegacyImportError> {
    (1..=IMPORTED_COPIES_MAX)
        .map(|copy| {
            if copy == 1 {
                with_suffix(legacy_path, IMPORTED_SUFFIX)
            } else {
                with_suffix(legacy_path, &format!("{IMPORTED_SUFFIX}.{copy}"))
            }
        })
        .find(|candidate| !candidate.exists())
        .ok_or_else(|| LegacyImportError::Rename {
            path: legacy_path.to_path_buf(),
            source: std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!("{IMPORTED_COPIES_MAX} imported copies already sit beside it"),
            ),
        })
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}
