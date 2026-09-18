#![cfg(test)]

use std::path::Path;

static TEST_MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../mimux-migrator/migrations");

#[tokio::test]
async fn profile_appearance_upgrade_preserves_profiles_and_constrains_only_pair_uniqueness() {
    use mimux_models::profiles::appearance::ProfileAppearance;
    let directory = tempfile::tempdir().unwrap();
    let path = mimux_infra::db::database_path_in(directory.path());
    let pool = mimux_infra::db::build_migration_pool(&path).await.unwrap();
    TEST_MIGRATOR.run_to(22, &pool).await.unwrap();
    sqlx::query("WITH RECURSIVE numbers(n) AS (SELECT 0 UNION ALL SELECT n + 1 FROM numbers WHERE n < 1514)
        INSERT INTO profile (profile_id, name, position) SELECT n * 3 + 1, 'profile-' || n, n FROM numbers")
        .execute(&pool).await.unwrap();
    sqlx::query("UPDATE profile_state SET active_profile_id = 4")
        .execute(&pool)
        .await
        .unwrap();
    mimux_infra::db::migrate_database(&path, &pool)
        .await
        .unwrap();
    let rows: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT profile_id, appearance_icon, appearance_color FROM profile ORDER BY profile_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(rows.len(), 1515);
    assert_eq!(
        rows[0],
        (1, "folder-git-2".to_owned(), "#f47700".to_owned())
    );
    assert_eq!(rows[1], (4, "git-branch".to_owned(), "#ef72a8".to_owned()));
    let mut appearances = std::collections::HashSet::new();
    for (_, icon, color) in &rows {
        assert!(appearances.insert(ProfileAppearance::try_new(icon, color).unwrap()));
    }
    let active: i64 = sqlx::query_scalar("SELECT active_profile_id FROM profile_state")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(active, 4);
    let foreign_keys = sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert!(foreign_keys.is_empty());
    mimux_infra::db::migrate_database(&path, &pool)
        .await
        .unwrap();
    let unchanged: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT profile_id, appearance_icon, appearance_color FROM profile ORDER BY profile_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(unchanged, rows);
    sqlx::query("UPDATE profile SET appearance_color = '#123456' WHERE profile_id = 1")
        .execute(&pool)
        .await
        .unwrap();
    assert_sql_rejected(&pool, "UPDATE profile SET appearance_icon = 'folder-git-2', appearance_color = '#123456' WHERE profile_id = 4").await;
}

async fn migrated_pool(root: &Path) -> sqlx::SqlitePool {
    let database_path = mimux_infra::db::database_path_in(root);
    let migration_pool = mimux_infra::db::build_migration_pool(&database_path)
        .await
        .unwrap();
    mimux_infra::db::migrate_database(&database_path, &migration_pool)
        .await
        .unwrap();
    migration_pool.close().await;
    let runtime_pool = mimux_infra::db::build_runtime_pool(&database_path)
        .await
        .unwrap();
    mimux_infra::db::check_database_ready(&runtime_pool)
        .await
        .unwrap();
    runtime_pool
}

async fn assert_sql_rejected(pool: &sqlx::SqlitePool, statement: &'static str) {
    assert!(
        sqlx::query(statement).execute(pool).await.is_err(),
        "statement unexpectedly succeeded: {statement}"
    );
}

async fn insert_project(pool: &sqlx::SqlitePool, project_id: &str) {
    let normalized = project_id.to_ascii_lowercase();
    sqlx::query(
        "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
         VALUES (?1, ?2, ?3, ?2)",
    )
    .bind(project_id)
    .bind(&normalized)
    .bind(format!("/projects/{normalized}"))
    .execute(pool)
    .await
    .unwrap();
}

#[test]
fn database_path_uses_the_application_name() {
    assert_eq!(
        mimux_infra::db::database_path_in(Path::new("/data")),
        std::path::PathBuf::from("/data/mimux/mimux.db")
    );
}

#[tokio::test]
async fn runtime_pool_creates_and_migrates_a_missing_database() {
    let directory = tempfile::tempdir().unwrap();
    let database_path = mimux_infra::db::database_path_in(directory.path());

    let pool = mimux_infra::db::build_runtime_pool(&database_path)
        .await
        .unwrap();
    let version_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations")
        .fetch_one(&pool)
        .await
        .unwrap();

    assert!(database_path.exists());
    assert_eq!(version_count, 30);
}

#[tokio::test]
async fn migrator_creates_the_database_idempotently_and_runtime_accepts_it() {
    let directory = tempfile::tempdir().unwrap();
    let database_path = mimux_infra::db::database_path_in(directory.path());
    let migration_pool = mimux_infra::db::build_migration_pool(&database_path)
        .await
        .unwrap();

    mimux_infra::db::migrate_database(&database_path, &migration_pool)
        .await
        .unwrap();
    mimux_infra::db::migrate_database(&database_path, &migration_pool)
        .await
        .unwrap();
    let ledger: Vec<(i64, String)> =
        sqlx::query_as("SELECT version, description FROM _sqlx_migrations ORDER BY version")
            .fetch_all(&migration_pool)
            .await
            .unwrap();
    assert_eq!(
        ledger,
        [
            (1, "initial schema".to_owned()),
            (2, "own projects".to_owned()),
            (3, "add profile keybar".to_owned()),
            (4, "add system settings".to_owned()),
            (5, "protect system settings".to_owned()),
            (6, "add cmd palette text submit".to_owned()),
            (7, "allow unlabeled cmd palette actions".to_owned()),
            (8, "add profile terminal tabs".to_owned()),
            (9, "add project viewable extensions".to_owned()),
            (10, "add autostart".to_owned()),
            (11, "add project file ignore mode".to_owned()),
            (12, "add file icon theme".to_owned()),
            (13, "add cmd palette action color".to_owned()),
            (14, "add project upload directory".to_owned()),
            (15, "add quick upload action".to_owned()),
            (16, "add project push notifications".to_owned()),
            (17, "add push subscriptions".to_owned()),
            (18, "inherit project push notifications".to_owned()),
            (19, "add connection pairing".to_owned()),
            (20, "add lan configuration".to_owned()),
            (21, "record pairing completion".to_owned()),
            (22, "remove lan hostname".to_owned()),
            (23, "add profile appearance".to_owned()),
            (24, "add project terminal tab title".to_owned()),
            (25, "add built in action appearance".to_owned()),
            (26, "unify terminal actions".to_owned()),
            (27, "add terminal layouts".to_owned()),
            (28, "add terminal controls".to_owned()),
            (29, "add arrow keys control".to_owned()),
            (30, "add terminal control appearance".to_owned()),
        ]
    );
    migration_pool.close().await;

    let runtime_pool = mimux_infra::db::build_runtime_pool(&database_path)
        .await
        .unwrap();
    mimux_infra::db::check_database_ready(&runtime_pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn arrow_keys_upgrade_preserves_controls_and_accepts_the_new_widget() {
    let directory = tempfile::tempdir().unwrap();
    let path = mimux_infra::db::database_path_in(directory.path());
    let pool = mimux_infra::db::build_migration_pool(&path).await.unwrap();
    TEST_MIGRATOR.run_to(28, &pool).await.unwrap();

    let placements_before: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM terminal_control_placement")
            .fetch_one(&pool)
            .await
            .unwrap();
    TEST_MIGRATOR.run_to(29, &pool).await.unwrap();
    let placements_after: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM terminal_control_placement")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(placements_after, placements_before);

    sqlx::query(
        "INSERT INTO terminal_control_placement
         (terminal_controls_id, keyboard_shown, position, widget, x, y)
         VALUES (1, 0, 4, 'arrow_keys', 8, 8)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let widget: String = sqlx::query_scalar(
        "SELECT widget FROM terminal_control_placement
         WHERE terminal_controls_id = 1 AND keyboard_shown = 0 AND position = 4",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(widget, "arrow_keys");
    assert!(
        sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&pool)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn control_appearance_upgrade_preserves_widget_and_action_placements() {
    let directory = tempfile::tempdir().unwrap();
    let path = mimux_infra::db::database_path_in(directory.path());
    let pool = mimux_infra::db::build_migration_pool(&path).await.unwrap();
    TEST_MIGRATOR.run_to(29, &pool).await.unwrap();
    let action_id: i64 = sqlx::query_scalar(
        "SELECT terminal_action_id FROM terminal_action ORDER BY terminal_action_id LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO terminal_control_placement
         (terminal_controls_id, keyboard_shown, position, terminal_action_id, x, y)
         VALUES (1, 0, 4, ?1, 64, 64)",
    )
    .bind(action_id)
    .execute(&pool)
    .await
    .unwrap();
    let placements_before: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM terminal_control_placement")
            .fetch_one(&pool)
            .await
            .unwrap();

    TEST_MIGRATOR.run_to(30, &pool).await.unwrap();

    let placements_after: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM terminal_control_placement")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(placements_after, placements_before);
    let action_placement_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM terminal_control_placement placement
         JOIN terminal_control control USING (terminal_control_id)
         WHERE control.terminal_action_id = ?1",
    )
    .bind(action_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(action_placement_count, 1);
    let action_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM terminal_action")
        .fetch_one(&pool)
        .await
        .unwrap();
    let control_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM terminal_control")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(control_count, action_count + 6);
    let defaults: Vec<(String, String)> = sqlx::query_as(
        "SELECT widget, opacity_behavior FROM terminal_control
         WHERE widget IS NOT NULL ORDER BY terminal_control_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        defaults,
        [
            ("keyboard_joystick".into(), "translucent".into()),
            ("keyboard_dpad".into(), "translucent".into()),
            ("arrow_keys".into(), "translucent".into()),
            (
                "scroll_roller".into(),
                "translucent_until_interaction".into()
            ),
            ("command_menu".into(), "opaque".into()),
            ("quick_read".into(), "translucent_until_interaction".into()),
        ]
    );
    assert!(
        sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&pool)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn version_thirteen_upgrade_preserves_layouts_and_defaults_project_uploads() {
    type PaletteEntryRow = (i64, i64, i64, Option<String>, Option<i64>);
    let directory = tempfile::tempdir().unwrap();
    let database_path = mimux_infra::db::database_path_in(directory.path());
    let pool = mimux_infra::db::build_migration_pool(&database_path)
        .await
        .unwrap();
    TEST_MIGRATOR.run_to(13, &pool).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO profile(profile_id, name, position) VALUES(1, 'work', 0);
         INSERT INTO project(project_id, display_name, directory, mux_session_name)
         VALUES('UP', 'Uploads', '/projects/up', 'up');
         INSERT INTO cmd_palette_menu VALUES(1, 1, 'Root', 'folder'), (2, 1, 'Child', 'folder');
         INSERT INTO cmd_palette_menu_entry(cmd_palette_menu_entry_id, profile_id, cmd_palette_menu_id, position, built_in_action, child_cmd_palette_menu_id)
         VALUES(1, 1, 1, 0, 'escape', NULL), (2, 1, 1, 1, NULL, 2);
         INSERT INTO profile_keybar_action(profile_keybar_action_id, profile_id, position, built_in_action)
         VALUES(1, 1, 0, 'tab');",
    ).execute(&pool).await.unwrap();
    TEST_MIGRATOR.run_to(15, &pool).await.unwrap();
    let upload: (String, String) = sqlx::query_as(
        "SELECT upload_directory_kind, upload_directory FROM project WHERE project_id = 'UP'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        upload,
        ("relative".to_owned(), ".mimux/uploaded".to_owned())
    );
    let entries: Vec<PaletteEntryRow> = sqlx::query_as(
        "SELECT cmd_palette_menu_entry_id, profile_id, position, built_in_action, child_cmd_palette_menu_id
         FROM cmd_palette_menu_entry ORDER BY position",
    ).fetch_all(&pool).await.unwrap();
    assert_eq!(
        entries,
        vec![
            (1, 1, 0, Some("escape".to_owned()), None),
            (2, 1, 1, None, Some(2))
        ]
    );
    let keybar: (i64, i64, i64, String) = sqlx::query_as(
        "SELECT profile_keybar_action_id, profile_id, position, built_in_action FROM profile_keybar_action",
    ).fetch_one(&pool).await.unwrap();
    assert_eq!(keybar, (1, 1, 0, "tab".to_owned()));
    sqlx::raw_sql(
        "INSERT INTO cmd_palette_menu_entry(profile_id, cmd_palette_menu_id, position, built_in_action) VALUES(1, 1, 2, 'quick_upload');
         INSERT INTO profile_keybar_action(profile_id, position, built_in_action) VALUES(1, 1, 'quick_upload');",
    ).execute(&pool).await.unwrap();
    assert!(sqlx::query(
        "INSERT INTO cmd_palette_menu_entry(profile_id, cmd_palette_menu_id, position, child_cmd_palette_menu_id) VALUES(1, 2, 0, 1)",
    ).execute(&pool).await.is_err());
}

#[tokio::test]
async fn version_ten_upgrade_enables_gitignore_for_existing_projects() {
    let directory = tempfile::tempdir().unwrap();
    let database_path = mimux_infra::db::database_path_in(directory.path());
    let pool = mimux_infra::db::build_migration_pool(&database_path)
        .await
        .unwrap();
    TEST_MIGRATOR.run_to(10, &pool).await.unwrap();
    sqlx::query(
        "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
         VALUES ('MUX', 'Mimux', '/projects/mimux', 'mimux')",
    )
    .execute(&pool)
    .await
    .unwrap();

    TEST_MIGRATOR.run(&pool).await.unwrap();

    let mode: String =
        sqlx::query_scalar("SELECT file_ignore_mode FROM project WHERE project_id = 'MUX'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(mode, "gitignore");
    assert_sql_rejected(
        &pool,
        "UPDATE project SET file_ignore_mode = 'unknown' WHERE project_id = 'MUX'",
    )
    .await;
}

#[tokio::test]
async fn version_eight_upgrade_defaults_existing_projects_to_markdown_quick_reads() {
    let directory = tempfile::tempdir().unwrap();
    let database_path = mimux_infra::db::database_path_in(directory.path());
    let pool = mimux_infra::db::build_migration_pool(&database_path)
        .await
        .unwrap();
    TEST_MIGRATOR.run_to(8, &pool).await.unwrap();
    sqlx::query(
        "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
         VALUES ('MUX', 'Mimux', '/projects/mimux', 'mimux')",
    )
    .execute(&pool)
    .await
    .unwrap();

    TEST_MIGRATOR.run(&pool).await.unwrap();

    let extensions: String =
        sqlx::query_scalar("SELECT viewable_extensions FROM project WHERE project_id = 'MUX'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(extensions, r#"["md"]"#);
    assert_sql_rejected(
        &pool,
        "UPDATE project SET viewable_extensions = '{\"md\": true}' WHERE project_id = 'MUX'",
    )
    .await;
}

#[tokio::test]
async fn version_one_upgrade_clears_legacy_memberships_and_installs_project_foreign_keys() {
    let directory = tempfile::tempdir().unwrap();
    let database_path = mimux_infra::db::database_path_in(directory.path());
    let pool = mimux_infra::db::build_migration_pool(&database_path)
        .await
        .unwrap();
    TEST_MIGRATOR.run_to(1, &pool).await.unwrap();
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO project_appearance (project_id) VALUES ('OLD')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_id, position) \
         VALUES (1, 'OLD', 0)",
    )
    .execute(&pool)
    .await
    .unwrap();

    mimux_infra::db::migrate_database(&database_path, &pool)
        .await
        .unwrap();

    let profile_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM profile")
        .fetch_one(&pool)
        .await
        .unwrap();
    let project_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM project")
        .fetch_one(&pool)
        .await
        .unwrap();
    let membership_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM profile_project")
        .fetch_one(&pool)
        .await
        .unwrap();
    let legacy_table_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema \
         WHERE type = 'table' AND name = 'project_appearance')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let foreign_keys: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT \"table\", \"from\", on_delete \
         FROM pragma_foreign_key_list('profile_project') ORDER BY \"table\"",
    )
    .fetch_all(&pool)
    .await
    .unwrap();

    assert_eq!(profile_count, 1);
    assert_eq!(project_count, 0);
    assert_eq!(membership_count, 0);
    assert!(!legacy_table_exists);
    assert_eq!(
        foreign_keys,
        [
            (
                "profile".to_owned(),
                "profile_id".to_owned(),
                "CASCADE".to_owned()
            ),
            (
                "project".to_owned(),
                "project_id".to_owned(),
                "CASCADE".to_owned()
            ),
        ]
    );
}

#[tokio::test]
async fn version_two_upgrade_removes_reconnect_and_seeds_profile_keybars() {
    let directory = tempfile::tempdir().unwrap();
    let database_path = mimux_infra::db::database_path_in(directory.path());
    let pool = mimux_infra::db::build_migration_pool(&database_path)
        .await
        .unwrap();
    TEST_MIGRATOR.run_to(2, &pool).await.unwrap();
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO cmd_palette_menu (profile_id, display_name, icon_id) \
         VALUES (1, 'Main', 'circle-dot'), (1, 'Tools', 'wrench')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO profile_cmd_palette (profile_id, cmd_palette_menu_id) VALUES (1, 1)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO cmd_palette_menu_entry (\
             profile_id, cmd_palette_menu_id, position, built_in_action\
         ) VALUES \
             (1, 1, 0, 'reconnect'),\
             (1, 2, 0, 'reconnect'),\
             (1, 2, 1, 'cycle_theme')",
    )
    .execute(&pool)
    .await
    .unwrap();

    TEST_MIGRATOR.run_to(3, &pool).await.unwrap();

    let menu_entries: Vec<(i64, i64, String)> = sqlx::query_as(
        "SELECT cmd_palette_menu_id, position, built_in_action \
         FROM cmd_palette_menu_entry ORDER BY cmd_palette_menu_id, position",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let keybar_actions: Vec<(i64, String)> = sqlx::query_as(
        "SELECT position, built_in_action \
         FROM profile_keybar_action WHERE profile_id = 1 ORDER BY position",
    )
    .fetch_all(&pool)
    .await
    .unwrap();

    assert_eq!(
        menu_entries,
        [
            (1, 0, "open_terminal_picker".to_owned()),
            (2, 0, "cycle_theme".to_owned()),
        ]
    );
    assert_eq!(
        keybar_actions,
        [
            (0, "escape".to_owned()),
            (1, "tab".to_owned()),
            (2, "control".to_owned()),
            (3, "alt".to_owned()),
            (4, "interrupt".to_owned()),
            (5, "backspace".to_owned()),
            (6, "left".to_owned()),
            (7, "up".to_owned()),
            (8, "down".to_owned()),
            (9, "right".to_owned()),
            (10, "home".to_owned()),
            (11, "end".to_owned()),
        ]
    );
    assert_sql_rejected(
        &pool,
        "INSERT INTO profile_keybar_action (profile_id, position, built_in_action) \
         VALUES (1, 12, 'reconnect')",
    )
    .await;
}

#[tokio::test]
async fn version_five_upgrade_preserves_text_actions_without_submitting_them() {
    let directory = tempfile::tempdir().unwrap();
    let database_path = mimux_infra::db::database_path_in(directory.path());
    let pool = mimux_infra::db::build_migration_pool(&database_path)
        .await
        .unwrap();
    TEST_MIGRATOR.run_to(5, &pool).await.unwrap();
    sqlx::query(
        "INSERT INTO cmd_palette_action (\
             cmd_palette_action_kind, display_name, icon_id, terminal_text\
         ) VALUES ('text', 'Status', 'terminal', 'git status')",
    )
    .execute(&pool)
    .await
    .unwrap();

    TEST_MIGRATOR.run_to(6, &pool).await.unwrap();

    let (text, submit): (String, bool) = sqlx::query_as(
        "SELECT terminal_text, terminal_text_submit \
         FROM cmd_palette_action WHERE display_name = 'Status'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(text, "git status");
    assert!(!submit);
}

#[tokio::test]
async fn version_six_upgrade_allows_unlabeled_actions_and_preserves_references() {
    let directory = tempfile::tempdir().unwrap();
    let database_path = mimux_infra::db::database_path_in(directory.path());
    let pool = mimux_infra::db::build_migration_pool(&database_path)
        .await
        .unwrap();
    TEST_MIGRATOR.run_to(6, &pool).await.unwrap();
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();
    let action_id: i64 = sqlx::query_scalar(
        "INSERT INTO cmd_palette_action (\
             cmd_palette_action_kind, display_name, icon_id, terminal_text\
         ) VALUES ('text', 'Status', 'terminal', 'git status') \
         RETURNING cmd_palette_action_id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO cmd_palette_menu (profile_id, display_name, icon_id) \
         VALUES (1, 'Main', 'circle-dot')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO cmd_palette_menu_entry (\
             profile_id, cmd_palette_menu_id, position, cmd_palette_action_id\
         ) VALUES (1, 1, 0, ?1)",
    )
    .bind(action_id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO profile_keybar_action (\
             profile_id, position, cmd_palette_action_id\
         ) VALUES (1, 0, ?1)",
    )
    .bind(action_id)
    .execute(&pool)
    .await
    .unwrap();

    TEST_MIGRATOR.run_to(7, &pool).await.unwrap();
    sqlx::query(
        "INSERT INTO cmd_palette_action (\
             cmd_palette_action_kind, icon_id, terminal_text, terminal_text_submit\
         ) VALUES \
             ('text', 'terminal', 'hx', 1),\
             ('text', 'square-terminal', 'htop', 1)",
    )
    .execute(&pool)
    .await
    .unwrap();

    let preserved_label: Option<String> = sqlx::query_scalar(
        "SELECT display_name FROM cmd_palette_action WHERE cmd_palette_action_id = ?1",
    )
    .bind(action_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let menu_reference_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM cmd_palette_menu_entry WHERE cmd_palette_action_id = ?1",
    )
    .bind(action_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let keybar_reference_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM profile_keybar_action WHERE cmd_palette_action_id = ?1",
    )
    .bind(action_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let unlabeled_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM cmd_palette_action WHERE display_name IS NULL")
            .fetch_one(&pool)
            .await
            .unwrap();

    assert_eq!(preserved_label.as_deref(), Some("Status"));
    assert_eq!(menu_reference_count, 1);
    assert_eq!(keybar_reference_count, 1);
    assert_eq!(unlabeled_count, 2);
    assert_sql_rejected(
        &pool,
        "DELETE FROM cmd_palette_action WHERE display_name = 'Status'",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "INSERT INTO cmd_palette_action (\
             cmd_palette_action_kind, display_name, icon_id, terminal_text\
         ) VALUES ('text', '', 'terminal', 'invalid')",
    )
    .await;
}

#[tokio::test]
async fn project_schema_enforces_identity_metadata_color_and_membership_ownership() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    insert_project(&pool, "MUX").await;
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_id, position) \
         VALUES (1, 'MUX', 0)",
    )
    .execute(&pool)
    .await
    .unwrap();

    for statement in [
        "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
         VALUES ('mux', 'lowercase id', '/projects/lower', 'lower')",
        "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
         VALUES ('REL', 'relative path', 'projects/rel', 'relative')",
        "INSERT INTO project (project_id, display_name, directory, mux_session_name, color) \
         VALUES ('CLR', 'bad color', '/projects/color', 'color', '#ABCDEF')",
        "INSERT INTO profile_project (profile_id, project_id, position) \
         VALUES (1, 'GHO', 1)",
    ] {
        assert_sql_rejected(&pool, statement).await;
    }

    sqlx::query("DELETE FROM project WHERE project_id = 'MUX'")
        .execute(&pool)
        .await
        .unwrap();
    let membership_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM profile_project")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(membership_count, 0);
}

#[tokio::test]
async fn readiness_rejects_an_unmigrated_database_without_creating_the_ledger() {
    let directory = tempfile::tempdir().unwrap();
    let database_path = mimux_infra::db::database_path_in(directory.path());
    let pool = mimux_infra::db::build_migration_pool(&database_path)
        .await
        .unwrap();

    let error = mimux_infra::db::check_database_ready(&pool)
        .await
        .unwrap_err();
    let ledger_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(\
            SELECT 1 FROM sqlite_schema \
            WHERE type = 'table' AND name = '_sqlx_migrations'\
        )",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    assert!(error.to_string().contains("database schema is not ready"));
    assert!(!ledger_exists);
}

#[tokio::test]
async fn migration_creates_the_singleton_profile_state_row() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;

    let state_count: i64 = sqlx::query_scalar("SELECT count(*) FROM profile_state")
        .fetch_one(&pool)
        .await
        .unwrap();

    assert_eq!(state_count, 1);
}

#[tokio::test]
async fn system_settings_are_global_constrained_and_use_application_defaults() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;

    let settings: (i64, String, bool, String) = sqlx::query_as(
        "SELECT system_settings_id, terminal_shell_lifecycle, autostart_enabled, \
                file_icon_theme \
         FROM system_settings",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        settings,
        (1, "shell".to_owned(), false, "catppuccin_latte".to_owned(),)
    );

    assert_sql_rejected(
        &pool,
        "INSERT INTO system_settings (system_settings_id) VALUES (2)",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "UPDATE system_settings SET terminal_shell_lifecycle = 'unknown'",
    )
    .await;
    assert_sql_rejected(&pool, "UPDATE system_settings SET autostart_enabled = 2").await;
    assert_sql_rejected(
        &pool,
        "UPDATE system_settings SET file_icon_theme = 'catppuccin_mocha'",
    )
    .await;
    assert_sql_rejected(&pool, "DELETE FROM system_settings").await;

    sqlx::query("UPDATE system_settings SET terminal_shell_lifecycle = 'shell'")
        .execute(&pool)
        .await
        .unwrap();
    let lifecycle: String =
        sqlx::query_scalar("SELECT terminal_shell_lifecycle FROM system_settings")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(lifecycle, "shell");
}

#[tokio::test]
async fn version_twelve_upgrade_defaults_existing_settings_to_catppuccin_latte() {
    let directory = tempfile::tempdir().unwrap();
    let database_path = mimux_infra::db::database_path_in(directory.path());
    let pool = mimux_infra::db::build_migration_pool(&database_path)
        .await
        .unwrap();
    TEST_MIGRATOR.run_to(11, &pool).await.unwrap();
    sqlx::query(
        "UPDATE system_settings \
         SET terminal_shell_lifecycle = 'tmux', autostart_enabled = 1",
    )
    .execute(&pool)
    .await
    .unwrap();

    TEST_MIGRATOR.run(&pool).await.unwrap();

    let settings: (String, bool, String) = sqlx::query_as(
        "SELECT terminal_shell_lifecycle, autostart_enabled, file_icon_theme \
         FROM system_settings",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        settings,
        ("tmux".to_owned(), true, "catppuccin_latte".to_owned())
    );
}

#[tokio::test]
async fn autostart_upgrade_preserves_existing_terminal_shell_lifecycle() {
    let directory = tempfile::tempdir().unwrap();
    let database_path = mimux_infra::db::database_path_in(directory.path());
    let pool = mimux_infra::db::build_migration_pool(&database_path)
        .await
        .unwrap();
    TEST_MIGRATOR.run_to(9, &pool).await.unwrap();
    sqlx::query("UPDATE system_settings SET terminal_shell_lifecycle = 'tmux'")
        .execute(&pool)
        .await
        .unwrap();

    mimux_infra::db::migrate_database(&database_path, &pool)
        .await
        .unwrap();

    let settings: (String, bool) =
        sqlx::query_as("SELECT terminal_shell_lifecycle, autostart_enabled FROM system_settings")
            .fetch_one(&pool)
            .await
            .unwrap();
    let context_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema \
         WHERE type = 'table' AND name = '_mimux_migration_context')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    assert_eq!(settings, ("tmux".to_owned(), false));
    assert!(!context_exists);
}

#[tokio::test]
async fn profile_file_filter_defaults_to_profile_projects() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    sqlx::query("INSERT INTO profile (name, position, appearance_color) VALUES ('work', 0, '#f47700'), ('personal', 1, '#ef72a8')")
        .execute(&pool)
        .await
        .unwrap();

    let filters: Vec<String> =
        sqlx::query_scalar("SELECT file_filter FROM profile ORDER BY position")
            .fetch_all(&pool)
            .await
            .unwrap();

    assert_eq!(filters, ["profile_projects", "profile_projects"]);
    assert_sql_rejected(
        &pool,
        "UPDATE profile SET file_filter = 'restricted' WHERE name = 'work'",
    )
    .await;
}
#[tokio::test]
async fn profile_project_rejects_an_unknown_profile() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    insert_project(&pool, "SHEL").await;

    let error = sqlx::query(
        "INSERT INTO profile_project (profile_id, project_id, position) \
         VALUES (99, 'SHEL', 0)",
    )
    .execute(&pool)
    .await
    .unwrap_err();

    assert!(error.to_string().contains("FOREIGN KEY constraint failed"));
}

#[tokio::test]
async fn profile_terminal_tabs_are_profile_scoped_and_follow_membership_lifetime() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    insert_project(&pool, "AAA").await;
    insert_project(&pool, "BET").await;
    sqlx::query("INSERT INTO profile (name, position, appearance_color) VALUES ('work', 0, '#f47700'), ('home', 1, '#ef72a8')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_id, position) \
         VALUES (1, 'AAA', 0), (2, 'BET', 0)",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO profile_terminal_tab (profile_id, project_id, session_name) \
         VALUES (1, 'AAA', 'shared'), (1, 'AAA', 'custom-name'), (2, 'BET', 'shared')",
    )
    .execute(&pool)
    .await
    .unwrap();

    assert_sql_rejected(
        &pool,
        "INSERT INTO profile_terminal_tab (profile_id, project_id, session_name) \
         VALUES (1, 'AAA', 'shared')",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "INSERT INTO profile_terminal_tab (profile_id, project_id, session_name) \
         VALUES (1, 'BET', 'foreign-project')",
    )
    .await;

    sqlx::query("DELETE FROM profile_project WHERE profile_id = 1 AND project_id = 'AAA'")
        .execute(&pool)
        .await
        .unwrap();
    let tabs: Vec<(i64, String)> = sqlx::query_as(
        "SELECT profile_id, session_name FROM profile_terminal_tab ORDER BY profile_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(tabs, [(2, "shared".to_owned())]);
}

#[tokio::test]
async fn new_profile_projects_start_without_a_color_override() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();
    insert_project(&pool, "LOM").await;
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_id, position) \
         VALUES (1, 'LOM', 0)",
    )
    .execute(&pool)
    .await
    .unwrap();

    let color: Option<String> = sqlx::query_scalar(
        "SELECT appearance_color_override \
             FROM project WHERE project_id = 'LOM'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    assert_eq!(color, None);
}

#[tokio::test]
async fn profile_rejects_duplicate_positions() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        sqlx::query("INSERT INTO profile (name, position, appearance_color) VALUES ('personal', 0, '#ef72a8')")
            .execute(&pool)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn profile_project_rejects_duplicate_project_ids_within_one_profile() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();
    insert_project(&pool, "SHEL").await;
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_id, position) \
         VALUES (1, 'SHEL', 0)",
    )
    .execute(&pool)
    .await
    .unwrap();

    assert!(
        sqlx::query(
            "INSERT INTO profile_project (profile_id, project_id, position) \
         VALUES (1, 'SHEL', 1)",
        )
        .execute(&pool)
        .await
        .is_err()
    );
}

#[tokio::test]
async fn database_pool_enforces_foreign_keys_and_wal_journal_mode() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;

    let foreign_keys: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
        .fetch_one(&pool)
        .await
        .unwrap();
    let journal_mode: String = sqlx::query_scalar("PRAGMA journal_mode")
        .fetch_one(&pool)
        .await
        .unwrap();

    assert_eq!(foreign_keys, 1);
    assert_eq!(journal_mode, "wal");
}

#[tokio::test]
async fn initial_schema_seeds_fixed_action_kinds_and_reusable_chords() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;

    let kinds: Vec<String> =
        sqlx::query_scalar("SELECT terminal_action_kind FROM terminal_action_kind ORDER BY 1")
            .fetch_all(&pool)
            .await
            .unwrap();
    let actions: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT display_name, key, modifier \
         FROM terminal_action JOIN terminal_action_key_combination USING (terminal_action_id) ORDER BY terminal_action_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();

    assert_eq!(kinds, ["built_in", "key_combination", "text"]);
    assert_eq!(
        actions,
        [
            ("Reverse search".into(), "r".into(), Some("control".into())),
            ("CTRL-L".into(), "l".into(), Some("control".into())),
            ("Suspend".into(), "z".into(), Some("control".into())),
            ("End of file".into(), "d".into(), Some("control".into())),
            ("Pipe".into(), "|".into(), None),
        ]
    );
}

#[tokio::test]
async fn terminal_action_rows_require_exactly_one_matching_payload_at_commit() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    let mut transaction = pool.begin().await.unwrap();
    sqlx::query("INSERT INTO terminal_action (terminal_action_id, terminal_action_kind, display_name, icon_id) VALUES (1000, 'text', 'Valid text', 'terminal')").execute(&mut *transaction).await.unwrap();
    sqlx::query("INSERT INTO terminal_action_text (terminal_action_id, terminal_text, submit) VALUES (1000, 'Olá mundo', 1)").execute(&mut *transaction).await.unwrap();
    transaction.commit().await.unwrap();
    assert_sql_rejected(&pool, "INSERT INTO terminal_action (terminal_action_id, terminal_action_kind) VALUES (1001, 'text')").await;
    assert_sql_rejected(
        &pool,
        "DELETE FROM terminal_action_text WHERE terminal_action_id = 1000",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "INSERT INTO terminal_action_key_combination (terminal_action_id, key) VALUES (1000, 'w')",
    )
    .await;
    assert_sql_rejected(&pool, "UPDATE terminal_action SET terminal_action_kind = 'key_combination' WHERE terminal_action_id = 1000").await;
    assert_sql_rejected(
        &pool,
        "UPDATE terminal_action_text SET submit = 2 WHERE terminal_action_id = 1000",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "UPDATE terminal_action_text SET terminal_text = char(10) WHERE terminal_action_id = 1000",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "UPDATE terminal_action_text SET terminal_text = char(133) WHERE terminal_action_id = 1000",
    )
    .await;
    assert_sql_rejected(&pool, "UPDATE terminal_action_key_combination SET key = '|', modifier = 'control' WHERE terminal_action_id = 1").await;
    assert_sql_rejected(&pool, "UPDATE terminal_action_key_combination SET key = 'enter', modifier = 'alt' WHERE terminal_action_id = 1").await;
    let mut transaction = pool.begin().await.unwrap();
    sqlx::query("DELETE FROM terminal_action_text WHERE terminal_action_id = 1000")
        .execute(&mut *transaction)
        .await
        .unwrap();
    sqlx::query("UPDATE terminal_action SET terminal_action_kind = 'key_combination' WHERE terminal_action_id = 1000").execute(&mut *transaction).await.unwrap();
    sqlx::query("INSERT INTO terminal_action_key_combination (terminal_action_id, key, modifier) VALUES (1000, 'w', 'alt')").execute(&mut *transaction).await.unwrap();
    transaction.commit().await.unwrap();
    sqlx::query("DELETE FROM terminal_action WHERE terminal_action_id = 1000")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&pool)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn cmd_palette_labels_reject_control_characters() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;

    assert_sql_rejected(
        &pool,
        "INSERT INTO terminal_action (\
             terminal_action_kind, display_name, icon_id\
         ) VALUES ('text', 'Invalid' || char(133), 'terminal')",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "UPDATE terminal_action SET display_name = 'Invalid' || char(133) \
         WHERE display_name = 'Pipe'",
    )
    .await;
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO cmd_palette_menu (cmd_palette_menu_id, root_cmd_palette_menu_id, display_name, icon_id) \
         VALUES (20, 20, 'Tools', 'circle-dot')",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert_sql_rejected(
        &pool,
        "INSERT INTO cmd_palette_menu (cmd_palette_menu_id, root_cmd_palette_menu_id, display_name, icon_id) \
         VALUES (21, 20, 'Invalid' || char(133), 'circle-dot')",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "UPDATE cmd_palette_menu SET display_name = 'Invalid' || char(133) \
         WHERE display_name = 'Tools'",
    )
    .await;
}

#[tokio::test]
async fn cmd_palette_menu_entries_reject_cross_graph_edges_and_cycles() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    sqlx::query("INSERT INTO profile (name, position, appearance_color) VALUES ('work', 0, '#f47700'), ('home', 1, '#ef72a8')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO cmd_palette_menu (cmd_palette_menu_id, root_cmd_palette_menu_id, display_name, icon_id) \
         VALUES (20, 20, 'Root', 'circle-dot'), (21, 20, 'Tools', 'wrench'), (22, 22, 'Other', 'house')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO cmd_palette_menu_entry (\
             root_cmd_palette_menu_id, cmd_palette_menu_id, position, child_cmd_palette_menu_id\
         ) VALUES (20, 20, 0, 21)",
    )
    .execute(&pool)
    .await
    .unwrap();

    assert_sql_rejected(
        &pool,
        "INSERT INTO cmd_palette_menu_entry (\
             root_cmd_palette_menu_id, cmd_palette_menu_id, position, child_cmd_palette_menu_id\
         ) VALUES (20, 21, 0, 22)",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "INSERT INTO cmd_palette_menu_entry (\
             root_cmd_palette_menu_id, cmd_palette_menu_id, position, child_cmd_palette_menu_id\
         ) VALUES (20, 21, 0, 20)",
    )
    .await;
}

#[tokio::test]
async fn cmd_palette_menu_entries_allow_create_project_session() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO cmd_palette_menu (cmd_palette_menu_id, root_cmd_palette_menu_id, display_name, icon_id) \
         VALUES (20, 20, 'Tools', 'circle-dot')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO cmd_palette_menu_entry (\
             root_cmd_palette_menu_id, cmd_palette_menu_id, position, terminal_action_id\
         ) VALUES (20, 20, 0, (SELECT terminal_action_id FROM terminal_action_built_in WHERE built_in_action = 'create_project_session'))",
    )
    .execute(&pool)
    .await
    .unwrap();

    assert_sql_rejected(
        &pool,
        "INSERT INTO cmd_palette_menu_entry (\
             root_cmd_palette_menu_id, cmd_palette_menu_id, position, terminal_action_id\
         ) VALUES (20, 20, 1, 99999)",
    )
    .await;
}

#[tokio::test]
async fn hostname_removal_preserves_saved_lan_access() {
    let directory = tempfile::tempdir().unwrap();
    let database_path = mimux_infra::db::database_path_in(directory.path());
    let pool = mimux_infra::db::build_migration_pool(&database_path)
        .await
        .unwrap();
    TEST_MIGRATOR.run_to(21, &pool).await.unwrap();
    sqlx::query("INSERT INTO lan_configuration VALUES (1, 1, 7682, 'mimux-existing.local')")
        .execute(&pool)
        .await
        .unwrap();
    mimux_infra::db::migrate_database(&database_path, &pool)
        .await
        .unwrap();
    let settings: (bool, u16) =
        sqlx::query_as("SELECT enabled, port FROM lan_configuration WHERE singleton = 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(settings, (true, 7682));
    let columns: Vec<String> =
        sqlx::query_scalar("SELECT name FROM pragma_table_info('lan_configuration')")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(columns, ["singleton", "enabled", "port"]);
    pool.close().await;
    let runtime_pool = mimux_infra::db::build_runtime_pool(&database_path)
        .await
        .unwrap();
    mimux_infra::db::check_database_ready(&runtime_pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn terminal_tab_title_upgrade_defaults_existing_projects_and_rejects_invalid_modes() {
    let directory = tempfile::tempdir().unwrap();
    let path = mimux_infra::db::database_path_in(directory.path());
    let pool = mimux_infra::db::build_migration_pool(&path).await.unwrap();
    TEST_MIGRATOR.run_to(23, &pool).await.unwrap();
    sqlx::query("INSERT INTO project (project_id, display_name, directory, mux_session_name) VALUES ('MX', 'Mimux', '/projects/mimux', 'mimux-work')")
        .execute(&pool).await.unwrap();
    mimux_infra::db::migrate_database(&path, &pool)
        .await
        .unwrap();
    let row: (String, String) = sqlx::query_as(
        "SELECT display_name, terminal_tab_title FROM project WHERE project_id = 'MX'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(row, ("Mimux".to_owned(), "icon_session_name".to_owned()));
    for title in ["icon_project_name", "session_name", "project_name", "icon"] {
        sqlx::query("UPDATE project SET terminal_tab_title = ? WHERE project_id = 'MX'")
            .bind(title)
            .execute(&pool)
            .await
            .unwrap();
    }
    assert_sql_rejected(&pool, "UPDATE project SET terminal_tab_title = ''").await;
    assert_sql_rejected(&pool, "UPDATE project SET terminal_tab_title = 'directory'").await;
    assert_sql_rejected(&pool, "UPDATE project SET terminal_tab_title = NULL").await;
    mimux_infra::db::migrate_database(&path, &pool)
        .await
        .unwrap();
    let title: String =
        sqlx::query_scalar("SELECT terminal_tab_title FROM project WHERE project_id = 'MX'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(title, "icon");
}

#[tokio::test]
async fn terminal_action_upgrade_preserves_definitions_appearances_and_placement_identities() {
    let directory = tempfile::tempdir().unwrap();
    let path = mimux_infra::db::database_path_in(directory.path());
    let pool = mimux_infra::db::build_migration_pool(&path).await.unwrap();
    TEST_MIGRATOR.run_to(25, &pool).await.unwrap();
    sqlx::raw_sql("INSERT INTO profile (profile_id, name, position) VALUES (1, 'work', 0);
        INSERT INTO cmd_palette_action (cmd_palette_action_id, cmd_palette_action_kind, display_name, icon_id, terminal_text, terminal_text_submit, color_override)
            VALUES (700, 'text', 'Clipboard', 'terminal', 'git status', 1, '#a0dd72');
        INSERT INTO terminal_built_in_action_appearance VALUES ('paste_clipboard', 'Clipboard', 'clipboard', '#39a89f'), ('begin_selection', NULL, 'text-select', '#123456');
        INSERT INTO cmd_palette_menu VALUES (20, 1, 'Root', 'folder'), (21, 1, 'Child', 'folder');
        INSERT INTO profile_cmd_palette VALUES (1, 20);
        INSERT INTO cmd_palette_menu_entry (cmd_palette_menu_entry_id, profile_id, cmd_palette_menu_id, position, cmd_palette_action_id, built_in_action, child_cmd_palette_menu_id)
            VALUES (31, 1, 20, 0, 700, NULL, NULL), (32, 1, 20, 1, NULL, 'paste_clipboard', NULL), (33, 1, 20, 2, NULL, NULL, 21), (34, 1, 21, 0, NULL, 'begin_selection', NULL);
        INSERT INTO profile_keybar_action (profile_keybar_action_id, profile_id, position, cmd_palette_action_id, built_in_action)
            VALUES (40, 1, 0, NULL, 'paste_clipboard'), (41, 1, 1, 700, NULL);").execute(&pool).await.unwrap();
    TEST_MIGRATOR.run_to(26, &pool).await.unwrap();
    let custom: (i64, String, String, String, bool) = sqlx::query_as("SELECT terminal_action_id, display_name, color_override, terminal_text, submit FROM terminal_action JOIN terminal_action_text USING (terminal_action_id) WHERE terminal_action_id = 700").fetch_one(&pool).await.unwrap();
    assert_eq!(
        custom,
        (
            700,
            "Clipboard".into(),
            "#a0dd72".into(),
            "git status".into(),
            true
        )
    );
    let paste: (i64, String, String, String) = sqlx::query_as("SELECT terminal_action_id, display_name, icon_id, color_override FROM terminal_action JOIN terminal_action_built_in USING (terminal_action_id) WHERE built_in_action = 'paste_clipboard'").fetch_one(&pool).await.unwrap();
    assert!(paste.0 > 700);
    assert_eq!(
        (&paste.1, &paste.2, &paste.3),
        (
            &"Clipboard".to_owned(),
            &"clipboard".to_owned(),
            &"#39a89f".to_owned()
        )
    );
    let selection: (Option<String>, Option<String>, Option<String>) = sqlx::query_as("SELECT display_name, icon_id, color_override FROM terminal_action JOIN terminal_action_built_in USING (terminal_action_id) WHERE built_in_action = 'begin_selection'").fetch_one(&pool).await.unwrap();
    assert_eq!(
        selection,
        (None, Some("text-select".into()), Some("#123456".into()))
    );
    let keybar: Vec<(i64, i64, i64)> = sqlx::query_as("SELECT profile_keybar_action_id, position, terminal_action_id FROM profile_keybar_action ORDER BY position").fetch_all(&pool).await.unwrap();
    assert_eq!(keybar, [(40, 0, paste.0), (41, 1, 700)]);
    let menu: Vec<(i64, i64, Option<i64>, Option<i64>)> = sqlx::query_as("SELECT cmd_palette_menu_entry_id, position, terminal_action_id, child_cmd_palette_menu_id FROM cmd_palette_menu_entry WHERE cmd_palette_menu_id = 20 ORDER BY position").fetch_all(&pool).await.unwrap();
    assert_eq!(
        menu,
        [
            (31, 0, Some(700), None),
            (32, 1, Some(paste.0), None),
            (33, 2, None, Some(21))
        ]
    );
    let built_in_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM terminal_action_built_in")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(built_in_count, 19);
    let removed: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_schema WHERE name IN ('cmd_palette_action', 'cmd_palette_action_kind', 'terminal_built_in_action_appearance')").fetch_one(&pool).await.unwrap();
    assert_eq!(removed, 0);
    let legacy_columns: i64 = sqlx::query_scalar("SELECT (SELECT COUNT(*) FROM pragma_table_info('profile_keybar_action') WHERE name = 'built_in_action') + (SELECT COUNT(*) FROM pragma_table_info('cmd_palette_menu_entry') WHERE name = 'built_in_action')").fetch_one(&pool).await.unwrap();
    assert_eq!(legacy_columns, 0);
    assert!(
        sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&pool)
            .await
            .unwrap()
            .is_empty()
    );
    mimux_infra::db::migrate_database(&path, &pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn terminal_layout_upgrade_preserves_setups_and_projects_inherit_personal() {
    let directory = tempfile::tempdir().unwrap();
    let path = mimux_infra::db::database_path_in(directory.path());
    let pool = mimux_infra::db::build_migration_pool(&path).await.unwrap();
    TEST_MIGRATOR.run_to(26, &pool).await.unwrap();
    sqlx::raw_sql("INSERT INTO profile (profile_id, name, position, appearance_color) VALUES (2, 'fun', 0, '#f47700'), (3, 'work', 1, '#39a89f');
        INSERT INTO cmd_palette_menu VALUES (30, 2, 'Main', 'terminal'), (31, 2, 'Tools', 'wrench'), (40, 3, 'Main', 'terminal');
        INSERT INTO profile_cmd_palette VALUES (2, 30), (3, 40);
        INSERT INTO cmd_palette_menu_entry (cmd_palette_menu_entry_id, profile_id, cmd_palette_menu_id, position, terminal_action_id, child_cmd_palette_menu_id) VALUES (50, 2, 30, 0, NULL, 31), (51, 2, 31, 0, 1, NULL), (52, 3, 40, 0, 2, NULL);
        INSERT INTO profile_keybar_action VALUES (60, 2, 0, 1), (61, 2, 1, 2), (62, 3, 0, 3);
        INSERT INTO project (project_id, display_name, directory, mux_session_name) VALUES ('AAA', 'Example', '/tmp/example', 'example');").execute(&pool).await.unwrap();
    mimux_infra::db::migrate_database(&path, &pool)
        .await
        .unwrap();
    let layouts: Vec<(i64, String, i64, i64)> = sqlx::query_as("SELECT terminal_layout_id, title, cmd_palette_menu_id, terminal_keybar_id FROM terminal_layout ORDER BY terminal_layout_id").fetch_all(&pool).await.unwrap();
    let controls: Vec<(i64, String)> = sqlx::query_as("SELECT terminal_layout_id, title FROM terminal_layout_controls JOIN terminal_controls USING (terminal_controls_id) ORDER BY terminal_layout_id").fetch_all(&pool).await.unwrap();
    assert_eq!(controls, [(2, "Default".into()), (3, "Default".into())]);
    assert_eq!(
        layouts,
        [(2, "personal".into(), 30, 2), (3, "work".into(), 40, 3)]
    );
    let keybars: Vec<(String, i64, i64, i64)> = sqlx::query_as("SELECT title, terminal_keybar_action_id, position, terminal_action_id FROM terminal_keybar_action JOIN terminal_keybar USING (terminal_keybar_id) ORDER BY terminal_keybar_action_id").fetch_all(&pool).await.unwrap();
    assert_eq!(
        keybars,
        [
            ("personal".into(), 60, 0, 1),
            ("personal".into(), 61, 1, 2),
            ("work".into(), 62, 0, 3)
        ]
    );
    let menus: Vec<(i64, String)> = sqlx::query_as("SELECT cmd_palette_menu_id, display_name FROM cmd_palette_menu ORDER BY cmd_palette_menu_id").fetch_all(&pool).await.unwrap();
    assert_eq!(
        menus,
        [
            (30, "personal".into()),
            (31, "Tools".into()),
            (40, "work".into())
        ]
    );
    let entries: Vec<(i64, i64, Option<i64>, Option<i64>)> = sqlx::query_as("SELECT cmd_palette_menu_entry_id, position, terminal_action_id, child_cmd_palette_menu_id FROM cmd_palette_menu_entry ORDER BY cmd_palette_menu_entry_id").fetch_all(&pool).await.unwrap();
    assert_eq!(
        entries,
        [
            (50, 0, None, Some(31)),
            (51, 0, Some(1), None),
            (52, 0, Some(2), None)
        ]
    );
    let default: i64 = sqlx::query_scalar("SELECT default_terminal_layout_id FROM system_settings")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(default, 2);
    let project_layout: Option<i64> =
        sqlx::query_scalar("SELECT terminal_layout_id FROM project WHERE project_id = 'AAA'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(project_layout, None);
    sqlx::query("INSERT INTO terminal_layout (title, icon_id, color, cmd_palette_menu_id, terminal_keybar_id) SELECT 'reading', icon_id, color, cmd_palette_menu_id, terminal_keybar_id FROM terminal_layout WHERE terminal_layout_id = 2").execute(&pool).await.unwrap();
    assert_sql_rejected(
        &pool,
        "DELETE FROM terminal_layout WHERE terminal_layout_id = 2",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "DELETE FROM terminal_keybar WHERE terminal_keybar_id = 2",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "UPDATE terminal_layout SET cmd_palette_menu_id = 31 WHERE terminal_layout_id = 3",
    )
    .await;
    sqlx::query("DELETE FROM profile")
        .execute(&pool)
        .await
        .unwrap();
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM terminal_layout")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 3);
    assert!(
        sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&pool)
            .await
            .unwrap()
            .is_empty()
    );
}
