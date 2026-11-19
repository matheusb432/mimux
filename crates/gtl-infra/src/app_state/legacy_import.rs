//! Imports gtl-server's own database, `gtl.db` in gtl's data root, into the application
//! database's git tables the first time the git module starts beside it.
//!
//! The legacy file stays beside the data root as `gtl.db.imported` for rollback.

use std::path::{Path, PathBuf};

use sqlx::{Connection as _, SqliteConnection, sqlite::SqliteConnectOptions};

use super::SqliteAppState;

/// The legacy database's file name in gtl's data root.
pub const LEGACY_DATABASE_FILE_NAME: &str = "gtl.db";
/// The suffix the legacy database files take once imported.
pub const IMPORTED_SUFFIX: &str = ".imported";
/// The `user_version` of the frozen gtl-server release whose schema this import reads.
pub const LEGACY_SCHEMA_VERSION: i64 = 28;

/// Copies legacy rows into the git tables, parents before the rows that reference them. The git
/// catalog seeds the `render_operations` and `render_targets` vocabularies with the frozen
/// release's rows. A legacy project becomes its settings and the legacy row core's startup
/// registration reads.
const LEGACY_COPIES: [&str; 13] = [
    "INSERT INTO main.git_project_settings (project_id, comparison_branch, favorite)
     SELECT id, comparison_branch, favorite FROM legacy.projects",
    "INSERT INTO main.git_legacy_projects (
        id, title, source_value, git_remote, color, export_include_in_all, groups_json,
        created_at, paused_at, unmanaged_at
     )
     SELECT project.id, project.title, source.source_value, project.git_remote, project.color,
        project.export_include_in_all,
        (
            SELECT json_group_array(group_name) FROM (
                SELECT group_name FROM legacy.project_groups
                WHERE project_id = project.id ORDER BY group_name
            )
        ),
        project.created_at, project.paused_at, project.unmanaged_at
     FROM legacy.projects AS project
     JOIN legacy.project_sources AS source USING (source_id)",
    "INSERT INTO main.git_project_status_index (
        project_id, source_value, comparison_branch, branch, commits_ahead, tracked_changes,
        untracked_changes, checked_at
     )
     SELECT status.project_id, source.source_value, status.comparison_branch, status.branch,
        status.commits_ahead, status.tracked_changes, status.untracked_changes, status.checked_at
     FROM legacy.project_status_index AS status
     JOIN legacy.project_sources AS source USING (source_id)",
    "INSERT INTO main.git_render_sources (id, kind, value, created_at, updated_at)
     SELECT id, kind, value, created_at, updated_at FROM legacy.render_sources",
    "INSERT INTO main.git_recent_renders (
        id, source_id, operation_id, target_id, argument, pinned_base, pinned_head, recipe_name,
        repo_name, range_label, commit_count, merge_branch, merge_upstream, rendered_at,
        project_id, render_status, comparison_name
     )
     SELECT id, source_id, operation_id, target_id, argument, pinned_base, pinned_head,
        recipe_name, repo_name, range_label, commit_count, merge_branch, merge_upstream,
        rendered_at, project_id, render_status, comparison_name
     FROM legacy.recent_renders",
    "INSERT INTO main.git_render_errors (id, recent_render_id, error_code, error_detail)
     SELECT id, recent_render_id, error_code, error_detail FROM legacy.render_errors",
    "INSERT INTO main.git_viewer_tabs (
        position, recipe_json, label_json, pinned, live, active, comparison_name, history_id
     )
     SELECT position, recipe_json, label_json, pinned, live, active, comparison_name, history_id
     FROM legacy.viewer_tabs",
    "INSERT INTO main.git_repository_extension_filters (repository_root, mode, extensions_json)
     SELECT repository_root, mode, extensions_json FROM legacy.repository_extension_filters",
    "INSERT INTO main.git_diff_file_reviews (id, repository_root, file_path, content_id)
     SELECT id, repository_root, file_path, content_id FROM legacy.diff_file_reviews",
    "INSERT INTO main.git_diff_texts (id, text_id, content)
     SELECT id, text_id, content FROM legacy.diff_texts",
    "INSERT INTO main.git_diff_text_file_reviews (id, file_path, content_id)
     SELECT id, file_path, content_id FROM legacy.diff_text_file_reviews",
    "INSERT INTO main.git_github_compare_diffs (id, repository, base, head, text_id, used_order)
     SELECT id, repository, base, head, text_id, used_order FROM legacy.github_compare_diffs",
    "INSERT INTO main.git_review_comments (
        id, comparison, file_path, content_id, side, first_line, last_line, excerpt_json, body
     )
     SELECT id, comparison, file_path, content_id, side, first_line, last_line, excerpt_json, body
     FROM legacy.review_comments",
];

/// What the import found in gtl's data root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegacyImport {
    /// No legacy database: a new box, or one whose database is already imported.
    Absent,
    /// The legacy database's rows now live in the git tables.
    Imported { rows: u64 },
    /// An earlier start copied the rows but stopped before renaming the legacy file.
    Renamed,
}

#[derive(Debug, thiserror::Error)]
pub enum LegacyImportError {
    #[error(
        "{path} has schema version {found}; only the frozen gtl-server release's version {LEGACY_SCHEMA_VERSION} imports"
    )]
    SchemaVersion { path: PathBuf, found: i64 },
    #[error("the legacy database {path} could not be read")]
    Read {
        path: PathBuf,
        #[source]
        source: sqlx::Error,
    },
    #[error("copying {path} into the git tables failed; the git tables are unchanged")]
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
    #[error(transparent)]
    Connection(#[from] anyhow::Error),
}

/// Copies `gtl.db` from `data_root` into the git tables in one transaction, then renames it
/// and its WAL files with [`IMPORTED_SUFFIX`].
///
/// The caller owns gtl's local endpoint, so no gtl-server writes the legacy file meanwhile.
///
/// # Errors
///
/// Refuses a legacy database at any schema version other than [`LEGACY_SCHEMA_VERSION`], and
/// leaves the git tables unchanged when the copy fails.
pub async fn import_legacy_database(
    state: &SqliteAppState,
    data_root: &Path,
) -> Result<LegacyImport, LegacyImportError> {
    let legacy_path = data_root.join(LEGACY_DATABASE_FILE_NAME);
    if !legacy_path.exists() {
        return Ok(LegacyImport::Absent);
    }
    checkpoint_legacy_database(&legacy_path).await?;
    let mut connection = state.connection().await?;
    let copy_error = |source| LegacyImportError::Copy {
        path: legacy_path.clone(),
        source,
    };
    let imported_before = has_imported(&mut connection).await.map_err(copy_error)?;
    let outcome = if imported_before {
        LegacyImport::Renamed
    } else {
        let rows = copy_legacy_database(&mut connection, &legacy_path)
            .await
            .map_err(copy_error)?;
        LegacyImport::Imported { rows }
    };
    drop(connection);
    rename_imported_files(&legacy_path)?;
    Ok(outcome)
}

/// Checks the legacy schema version and folds its WAL into the main file, so the renamed copy
/// stands alone.
async fn checkpoint_legacy_database(legacy_path: &Path) -> Result<(), LegacyImportError> {
    let read_error = |source| LegacyImportError::Read {
        path: legacy_path.to_path_buf(),
        source,
    };
    let mut legacy = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(legacy_path)
            .busy_timeout(std::time::Duration::from_secs(5)),
    )
    .await
    .map_err(read_error)?;
    let found: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut legacy)
        .await
        .map_err(read_error)?;
    if found != LEGACY_SCHEMA_VERSION {
        return Err(LegacyImportError::SchemaVersion {
            path: legacy_path.to_path_buf(),
            found,
        });
    }
    sqlx::raw_sql("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(&mut legacy)
        .await
        .map_err(read_error)?;
    legacy.close().await.map_err(read_error)
}

async fn has_imported(connection: &mut SqliteConnection) -> sqlx::Result<bool> {
    sqlx::query_scalar!(r#"SELECT EXISTS(SELECT 1 FROM git_legacy_imports) AS "imported!: bool""#)
        .fetch_one(connection)
        .await
}

async fn copy_legacy_database(
    connection: &mut SqliteConnection,
    legacy_path: &Path,
) -> sqlx::Result<u64> {
    sqlx::query("ATTACH DATABASE ?1 AS legacy")
        .bind(legacy_path.to_string_lossy().into_owned())
        .persistent(false)
        .execute(&mut *connection)
        .await?;
    let copied = copy_attached_tables(connection).await;
    let detached = sqlx::raw_sql("DETACH DATABASE legacy")
        .execute(&mut *connection)
        .await;
    let rows = copied?;
    detached?;
    Ok(rows)
}

async fn copy_attached_tables(connection: &mut SqliteConnection) -> sqlx::Result<u64> {
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::raw_sql("PRAGMA defer_foreign_keys = ON")
        .execute(&mut *transaction)
        .await?;
    let mut rows = 0_u64;
    for copy in LEGACY_COPIES {
        let copied = sqlx::raw_sql(copy).execute(&mut *transaction).await?;
        rows = rows.saturating_add(copied.rows_affected());
    }
    let rows_recorded = i64::try_from(rows).unwrap_or(i64::MAX);
    sqlx::query!(
        "INSERT INTO git_legacy_imports (schema_version, rows) VALUES (?1, ?2)",
        LEGACY_SCHEMA_VERSION,
        rows_recorded
    )
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(rows)
}

/// Renamed copies a box may keep, so an import never replaces an earlier one's rollback file.
const IMPORTED_COPIES_MAX: u32 = 100;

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
                "every imported copy name is taken",
            ),
        })
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut suffixed = path.as_os_str().to_owned();
    suffixed.push(suffix);
    suffixed.into()
}

#[cfg(test)]
mod tests;
