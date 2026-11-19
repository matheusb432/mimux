//! Imports loom-server's catalogue, `loom.sqlite3`, into core's projects and profiles the first
//! time a server starts beside it.
//!
//! Loom's projects already in core take loom's catalogue fields (git remote, affiliation, export
//! inclusion, groups, management, and how a shared pause was selected) while core keeps its own
//! names, paths, sessions and pause; loom's other projects join core as they are, unless one of
//! their unique values is taken. Loom's profiles merge into core's by name: a missing profile is
//! created with a shared ID derived from its name, so two boxes importing their own copies create
//! one record, and each profile gains the members it lacks after its own. Which profile is active
//! stays each box's own. The capture triggers version every write, so the imported records
//! replicate as this box's latest. The legacy file stays beside its directory as
//! `loom.sqlite3.imported` for rollback.

use std::{
    collections::HashSet,
    fmt::Write as _,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
};

use mimux_models::profiles::appearance::ProfileAppearance;
use sha2::{Digest as _, Sha256};
use sqlx::{Connection as _, Row as _, SqliteConnection, SqlitePool, sqlite::SqliteConnectOptions};

/// The last migration of the frozen loom release whose schema this import reads.
pub const LOOM_SCHEMA_VERSION: i64 = 11;
const IMPORTED_SUFFIX: &str = ".imported";
const IMPORTED_COPIES_MAX: u32 = 16;
const LEGACY_WAIT_MAX: std::time::Duration = std::time::Duration::from_secs(5);

/// Where loom-server kept its database and the socket that tells whether it still runs.
#[derive(Clone, Debug)]
pub struct LoomLegacyPaths {
    pub database: PathBuf,
    pub socket: PathBuf,
}

impl LoomLegacyPaths {
    /// Loom's default data directory, `$XDG_DATA_HOME/loom` or `~/.local/share/loom`.
    #[must_use]
    pub fn from_data_directory(directory: &Path) -> Self {
        Self {
            database: directory.join("loom.sqlite3"),
            socket: directory.join("server").join("grpc.sock"),
        }
    }
}

/// What the import found of loom-server's database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoomImport {
    /// No legacy database: a new box, or one whose database is already imported.
    Absent,
    /// loom-server still answers on its socket, so the import waits for a start after it stops.
    ServerRunning,
    /// The catalogue merged into core's projects and profiles.
    Imported(LoomImportCounts),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoomImportCounts {
    pub projects_updated: u64,
    pub projects_added: u64,
    /// Loom projects core lacked whose title, directory or session name another project holds.
    pub projects_skipped: Vec<String>,
    pub profiles_added: u64,
    pub profile_members_added: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum LoomImportError {
    #[error(
        "{path} is at loom migration {found:?}; only the frozen loom release's migration {LOOM_SCHEMA_VERSION} imports"
    )]
    SchemaVersion { path: PathBuf, found: Option<i64> },
    #[error("the legacy database {path} could not be read")]
    Read {
        path: PathBuf,
        #[source]
        source: sqlx::Error,
    },
    #[error("merging {path} into core's projects failed; core's projects are unchanged")]
    Merge {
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

/// Merges loom's catalogue at `paths` into core's tables of `pool`'s database in one
/// transaction, then renames the legacy file and its WAL files with an `.imported` suffix.
///
/// `home` expands loom's `~/` directories.
///
/// # Errors
///
/// Refuses a legacy database at any migration other than [`LOOM_SCHEMA_VERSION`], and leaves
/// core's tables unchanged when the merge fails.
pub async fn import_loom_database(
    pool: &SqlitePool,
    paths: &LoomLegacyPaths,
    home: &Path,
) -> Result<LoomImport, LoomImportError> {
    if !paths.database.exists() {
        return Ok(LoomImport::Absent);
    }
    if UnixStream::connect(&paths.socket).is_ok() {
        return Ok(LoomImport::ServerRunning);
    }
    check_legacy_database(&paths.database).await?;
    let merge_error = |source| LoomImportError::Merge {
        path: paths.database.clone(),
        source,
    };
    let mut connection = pool.acquire().await.map_err(merge_error)?;
    sqlx::query("ATTACH DATABASE ? AS loom")
        .bind(paths.database.to_string_lossy().into_owned())
        .execute(&mut *connection)
        .await
        .map_err(merge_error)?;
    let merged = merge(&mut connection, home).await;
    let detached = sqlx::query("DETACH DATABASE loom")
        .execute(&mut *connection)
        .await;
    let counts = merged.map_err(merge_error)?;
    detached.map_err(merge_error)?;
    drop(connection);
    rename_imported(&paths.database)?;
    Ok(LoomImport::Imported(counts))
}

async fn check_legacy_database(path: &Path) -> Result<(), LoomImportError> {
    let read_error = |source| LoomImportError::Read {
        path: path.to_path_buf(),
        source,
    };
    let mut connection = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(path)
            .busy_timeout(LEGACY_WAIT_MAX),
    )
    .await
    .map_err(read_error)?;
    sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(&mut connection)
        .await
        .map_err(read_error)?;
    let found: Option<i64> =
        sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations WHERE success")
            .fetch_one(&mut connection)
            .await
            .map_err(read_error)?;
    connection.close().await.map_err(read_error)?;
    if found == Some(LOOM_SCHEMA_VERSION) {
        Ok(())
    } else {
        Err(LoomImportError::SchemaVersion {
            path: path.to_path_buf(),
            found,
        })
    }
}

async fn merge(
    connection: &mut SqliteConnection,
    home: &Path,
) -> Result<LoomImportCounts, sqlx::Error> {
    let mut transaction = connection.begin().await?;
    let mut counts = LoomImportCounts::default();
    let home = home.to_string_lossy().into_owned();

    counts.projects_updated = sqlx::query(
        "UPDATE project SET
            git_remote = loom_project.git_remote,
            affiliation = loom_project.affiliation,
            include_in_full_export = coalesce(loom_project.export_include_in_all, 1),
            unmanaged_at = loom_project.unmanaged_at,
            paused_by = CASE
                WHEN project.paused_at IS NULL THEN NULL
                ELSE coalesce(loom_project.paused_by, project.paused_by)
            END
        FROM loom.projects AS loom_project
        WHERE loom_project.id = project.project_id",
    )
    .execute(&mut *transaction)
    .await?
    .rows_affected();

    insert_missing_projects(&mut transaction, &home, &mut counts).await?;

    sqlx::query(
        "INSERT OR IGNORE INTO project_group (project_id, group_name)
        SELECT project_id, group_name FROM loom.project_groups
        WHERE project_id IN (SELECT project_id FROM project)",
    )
    .execute(&mut *transaction)
    .await?;

    merge_profiles(&mut transaction, &mut counts).await?;
    transaction.commit().await?;
    Ok(counts)
}

/// Loom's projects core lacks, unless another project holds one of their unique values.
async fn insert_missing_projects(
    transaction: &mut SqliteConnection,
    home: &str,
    counts: &mut LoomImportCounts,
) -> Result<(), sqlx::Error> {
    let missing = sqlx::query(
        "SELECT
            loom_project.id,
            loom_project.title,
            CASE
                WHEN source.source_value LIKE '~/%' THEN ?1 || substr(source.source_value, 2)
                ELSE source.source_value
            END AS directory,
            loom_project.mux_session_name
        FROM loom.projects AS loom_project
        JOIN loom.project_sources AS source USING (source_id)
        WHERE loom_project.id NOT IN (SELECT project_id FROM project)
        ORDER BY loom_project.id",
    )
    .bind(home)
    .fetch_all(&mut *transaction)
    .await?;
    for row in missing {
        let id: String = row.try_get("id")?;
        let added = sqlx::query(
            "INSERT INTO project (
                project_id, display_name, directory, mux_session_name, color, created_at,
                paused_at, paused_by, git_remote, affiliation, include_in_full_export, unmanaged_at
            )
            SELECT
                loom_project.id, loom_project.title, ?2, loom_project.mux_session_name,
                loom_project.color, loom_project.created_at, loom_project.paused_at,
                CASE WHEN loom_project.paused_at IS NULL THEN NULL
                    ELSE coalesce(loom_project.paused_by, 'id') END,
                loom_project.git_remote, loom_project.affiliation,
                coalesce(loom_project.export_include_in_all, 1), loom_project.unmanaged_at
            FROM loom.projects AS loom_project
            WHERE loom_project.id = ?1
              AND NOT EXISTS (
                  SELECT 1 FROM project
                  WHERE display_name = loom_project.title
                     OR directory = ?2
                     OR mux_session_name = loom_project.mux_session_name
              )",
        )
        .bind(&id)
        .bind(row.try_get::<String, _>("directory")?)
        .execute(&mut *transaction)
        .await?
        .rows_affected();
        if added == 0 {
            counts.projects_skipped.push(id);
        } else {
            counts.projects_added += added;
        }
    }
    Ok(())
}

/// Each loom profile into core's profile of its name, created when missing, gaining the members
/// it lacks after its own.
async fn merge_profiles(
    transaction: &mut SqliteConnection,
    counts: &mut LoomImportCounts,
) -> Result<(), sqlx::Error> {
    let profiles: Vec<String> =
        sqlx::query_scalar("SELECT profile_name FROM loom.project_profiles ORDER BY profile_name")
            .fetch_all(&mut *transaction)
            .await?;
    for name in profiles {
        let existing: Option<i64> =
            sqlx::query_scalar("SELECT profile_id FROM profile WHERE name = ?1")
                .bind(&name)
                .fetch_optional(&mut *transaction)
                .await?;
        let profile_id = match existing {
            Some(profile_id) => profile_id,
            None => insert_profile(transaction, &name, counts).await?,
        };
        let members: Vec<String> = sqlx::query_scalar(
            "SELECT member.project_id FROM loom.project_profile_projects AS member
            JOIN project ON project.project_id = member.project_id
            WHERE member.profile_name = ?1
              AND member.project_id NOT IN (
                  SELECT project_id FROM profile_project WHERE profile_id = ?2
              )
            ORDER BY member.position",
        )
        .bind(&name)
        .bind(profile_id)
        .fetch_all(&mut *transaction)
        .await?;
        for project_id in members {
            counts.profile_members_added += sqlx::query(
                "INSERT INTO profile_project (profile_id, project_id, position)
                SELECT ?1, project_id,
                    CASE WHEN paused_at IS NULL AND unmanaged_at IS NULL THEN (
                        SELECT coalesce(max(position) + 1, 0) FROM profile_project
                        WHERE profile_id = ?1
                    ) END
                FROM project WHERE project_id = ?2",
            )
            .bind(profile_id)
            .bind(&project_id)
            .execute(&mut *transaction)
            .await?
            .rows_affected();
        }
    }

    Ok(())
}

/// Creates the profile an loom profile names, with a shared ID every importing box derives alike.
async fn insert_profile(
    transaction: &mut SqliteConnection,
    name: &str,
    counts: &mut LoomImportCounts,
) -> Result<i64, sqlx::Error> {
    counts.profiles_added += 1;
    let appearance = unused_profile_appearance(&mut *transaction).await?;
    sqlx::query_scalar(
        "INSERT INTO profile (name, position, shared_id, appearance_icon, appearance_color)
        VALUES (?1, (SELECT coalesce(max(position) + 1, 0) FROM profile), ?2, ?3, ?4)
        RETURNING profile_id",
    )
    .bind(name)
    .bind(profile_shared_id(name))
    .bind(appearance.icon().as_str())
    .bind(appearance.color().rgb().to_string())
    .fetch_one(&mut *transaction)
    .await
}

/// The first appearance no profile holds, as creating a profile picks it.
async fn unused_profile_appearance(
    connection: &mut SqliteConnection,
) -> Result<ProfileAppearance, sqlx::Error> {
    let assigned: Vec<(String, String)> =
        sqlx::query_as("SELECT appearance_icon, appearance_color FROM profile")
            .fetch_all(&mut *connection)
            .await?;
    let assigned: HashSet<ProfileAppearance> = assigned
        .iter()
        .filter_map(|(icon, color)| ProfileAppearance::try_new(icon, color).ok())
        .collect();
    ProfileAppearance::candidates()
        .find(|candidate| !assigned.contains(candidate))
        .ok_or_else(|| sqlx::Error::Protocol("every profile appearance is in use".to_owned()))
}

/// The shared ID an imported profile takes, the same on every box that imports it.
fn profile_shared_id(name: &str) -> String {
    let digest = Sha256::digest(format!("loom-profile:{name}").as_bytes());
    digest[..16]
        .iter()
        .fold(String::with_capacity(32), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

fn rename_imported(path: &Path) -> Result<(), LoomImportError> {
    let rename_error = |source| LoomImportError::Rename {
        path: path.to_path_buf(),
        source,
    };
    let target = (0..IMPORTED_COPIES_MAX)
        .map(|copy| {
            let suffix = if copy == 0 {
                IMPORTED_SUFFIX.to_owned()
            } else {
                format!("{IMPORTED_SUFFIX}.{copy}")
            };
            PathBuf::from(format!("{}{suffix}", path.display()))
        })
        .find(|candidate| !candidate.exists())
        .ok_or_else(|| {
            rename_error(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "every imported copy name is taken",
            ))
        })?;
    for extension in ["-wal", "-shm"] {
        let companion = PathBuf::from(format!("{}{extension}", path.display()));
        if companion.exists() {
            std::fs::rename(&companion, format!("{}{extension}", target.display()))
                .map_err(rename_error)?;
        }
    }
    std::fs::rename(path, &target).map_err(rename_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imported_profiles_share_an_id_derived_from_their_name() {
        let id = profile_shared_id("gus");
        assert_eq!(id.len(), 32);
        assert!(
            id.bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        );
        assert_eq!(id, profile_shared_id("gus"));
        assert_ne!(id, profile_shared_id("work"));
    }
}
