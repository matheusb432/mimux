use std::path::Path;

use sqlx::{
    AssertSqlSafe, Connection as _, SqliteConnection,
    sqlite::{SqliteConnectOptions, SqliteJournalMode},
};

use super::{
    IMPORTED_SUFFIX, LEGACY_DATABASE_FILE_NAME, LegacyImport, LegacyImportError,
    import_legacy_database,
};
use crate::app_state::SqliteAppState;

/// The frozen gtl-server release's schema, vocabularies and schema version.
const LEGACY_SCHEMA: &str = include_str!("legacy_schema.sql");

const LEGACY_ROWS: &str = "
INSERT INTO project_sources (source_id, source_kind, source_value)
VALUES (4, 'directory', '/repositories/example');
INSERT INTO projects (id, source_id, title, created_at, comparison_branch, favorite)
VALUES ('EX', 4, 'Example', '2026-01-01T00:00:00.000Z', 'develop', 1);
INSERT INTO project_groups (project_id, group_name) VALUES ('EX', 'tools');
INSERT INTO render_sources (id, kind, value, created_at)
VALUES (9, 'directory', '/repositories/example', '2026-01-01T00:00:00Z');
INSERT INTO recent_renders
  (id, source_id, operation_id, target_id, pinned_base, pinned_head, repo_name, range_label,
   rendered_at, project_id)
VALUES (3, 9, 1, 2, 'base', 'head', 'example', 'base..head', '2026-01-01T00:00:00Z', 'EX');
INSERT INTO viewer_tabs (position, recipe_json, pinned, live, active, history_id)
VALUES (0, '{}', 1, 0, 1, 3);
INSERT INTO review_comments
  (comparison, file_path, content_id, side, first_line, last_line, excerpt_json, body)
VALUES ('base..head', 'src/lib.rs', zeroblob(32), 'new', 1, 2, '[]', 'Rename this');
";

struct Fixture {
    _directory: tempfile::TempDir,
    data_root: std::path::PathBuf,
    state: SqliteAppState,
}

impl Fixture {
    async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let data_root = directory.path().join("git-tools");
        std::fs::create_dir(&data_root).unwrap();
        let state = SqliteAppState::open_for_test(&directory.path().join("mimux"))
            .await
            .unwrap();
        Self {
            _directory: directory,
            data_root,
            state,
        }
    }

    async fn write_legacy(&self, sql: &str) -> SqliteConnection {
        let mut legacy = SqliteConnection::connect_with(
            &SqliteConnectOptions::new()
                .filename(self.legacy_path())
                .create_if_missing(true)
                .journal_mode(SqliteJournalMode::Wal),
        )
        .await
        .unwrap();
        sqlx::raw_sql(LEGACY_SCHEMA)
            .execute(&mut legacy)
            .await
            .unwrap();
        sqlx::raw_sql(AssertSqlSafe(sql.to_owned()))
            .execute(&mut legacy)
            .await
            .unwrap();
        legacy
    }

    fn legacy_path(&self) -> std::path::PathBuf {
        self.data_root.join(LEGACY_DATABASE_FILE_NAME)
    }

    async fn count(&self, table: &str) -> i64 {
        sqlx::query_scalar(AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
            .fetch_one(&mut *self.state.connection().await.unwrap())
            .await
            .unwrap()
    }
}

fn imported(path: &Path) -> std::path::PathBuf {
    let mut imported = path.as_os_str().to_owned();
    imported.push(IMPORTED_SUFFIX);
    imported.into()
}

#[tokio::test]
async fn a_box_without_a_legacy_database_imports_nothing() {
    let fixture = Fixture::new().await;

    let outcome = import_legacy_database(&fixture.state, &fixture.data_root)
        .await
        .unwrap();

    assert_eq!(outcome, LegacyImport::Absent);
    assert_eq!(fixture.count("git_legacy_imports").await, 0);
}

#[tokio::test]
async fn the_frozen_release_database_moves_into_the_git_tables_and_stays_beside_them_renamed() {
    let fixture = Fixture::new().await;
    // An open writer keeps rows in the WAL, which the import folds in before renaming.
    let writer = fixture.write_legacy(LEGACY_ROWS).await;

    let outcome = import_legacy_database(&fixture.state, &fixture.data_root)
        .await
        .unwrap();
    writer.close().await.unwrap();

    assert_eq!(outcome, LegacyImport::Imported { rows: 6 });
    let mut connection = fixture.state.connection().await.unwrap();
    let settings: (String, bool) = sqlx::query_as(
        "SELECT comparison_branch, favorite FROM git_project_settings WHERE project_id = 'EX'",
    )
    .fetch_one(&mut *connection)
    .await
    .unwrap();
    assert_eq!(settings, ("develop".into(), true));
    let legacy: (String, String, String) = sqlx::query_as(
        "SELECT title, source_value, groups_json FROM git_legacy_projects WHERE id = 'EX'",
    )
    .fetch_one(&mut *connection)
    .await
    .unwrap();
    assert_eq!(
        legacy,
        (
            "Example".into(),
            "/repositories/example".into(),
            r#"["tools"]"#.into()
        )
    );
    let tab_history: i64 = sqlx::query_scalar("SELECT history_id FROM git_viewer_tabs")
        .fetch_one(&mut *connection)
        .await
        .unwrap();
    assert_eq!(tab_history, 3);
    let inserted = sqlx::query(
        "INSERT INTO git_render_sources (kind, value, created_at) VALUES ('text', 'next', 'now')",
    )
    .execute(&mut *connection)
    .await
    .unwrap();
    assert_eq!(
        inserted.last_insert_rowid(),
        10,
        "AUTOINCREMENT continues after the import"
    );
    drop(connection);
    assert!(!fixture.legacy_path().exists());
    let mut renamed = SqliteConnection::connect_with(
        &SqliteConnectOptions::new().filename(imported(&fixture.legacy_path())),
    )
    .await
    .unwrap();
    let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM projects")
        .fetch_one(&mut renamed)
        .await
        .unwrap();
    assert_eq!(
        kept, 1,
        "the renamed file keeps every legacy row for rollback"
    );
}

#[tokio::test]
async fn another_schema_version_is_refused_and_left_in_place() {
    let fixture = Fixture::new().await;
    drop(
        fixture
            .write_legacy(&format!("{LEGACY_ROWS} PRAGMA user_version = 27;"))
            .await,
    );

    let error = import_legacy_database(&fixture.state, &fixture.data_root)
        .await
        .unwrap_err();

    assert!(
        matches!(error, LegacyImportError::SchemaVersion { found: 27, .. }),
        "{error:?}"
    );
    assert!(fixture.legacy_path().exists());
    assert_eq!(fixture.count("git_project_settings").await, 0);
}

#[tokio::test]
async fn a_failed_copy_leaves_the_git_tables_and_the_legacy_file_unchanged() {
    let fixture = Fixture::new().await;
    drop(fixture.write_legacy(LEGACY_ROWS).await);
    sqlx::raw_sql(
        "INSERT INTO git_legacy_projects (id, title, source_value, created_at)
         VALUES ('EX', 'Already here', '/repositories/already-here', '2026-01-01T00:00:00.000Z');",
    )
    .execute(&mut *fixture.state.connection().await.unwrap())
    .await
    .unwrap();

    let error = import_legacy_database(&fixture.state, &fixture.data_root)
        .await
        .unwrap_err();

    assert!(matches!(error, LegacyImportError::Copy { .. }), "{error:?}");
    assert!(fixture.legacy_path().exists());
    assert_eq!(fixture.count("git_legacy_projects").await, 1);
    assert_eq!(fixture.count("git_project_settings").await, 0);
    assert_eq!(fixture.count("git_legacy_imports").await, 0);
}

#[tokio::test]
async fn a_start_after_an_interrupted_rename_renames_without_copying_again() {
    let fixture = Fixture::new().await;
    drop(fixture.write_legacy(LEGACY_ROWS).await);
    import_legacy_database(&fixture.state, &fixture.data_root)
        .await
        .unwrap();
    std::fs::rename(imported(&fixture.legacy_path()), fixture.legacy_path()).unwrap();

    let outcome = import_legacy_database(&fixture.state, &fixture.data_root)
        .await
        .unwrap();

    assert_eq!(outcome, LegacyImport::Renamed);
    assert_eq!(fixture.count("git_project_settings").await, 1);
    assert!(!fixture.legacy_path().exists());
}
