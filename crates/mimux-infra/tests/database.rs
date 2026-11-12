#![cfg(test)]

use std::path::Path;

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

#[tokio::test]
async fn navigation_controls_upgrade_preserves_layouts_and_action_appearance() {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    let migrator = sqlx::migrate!("../mimux-migrator/migrations");
    let previous = sqlx::migrate::Migrator::with_migrations(
        migrator
            .iter()
            .filter(|migration| migration.version < 10)
            .cloned()
            .collect(),
    );
    previous.run(&pool).await.unwrap();
    sqlx::query("UPDATE terminal_action SET display_name = 'My escape', icon_id = 'keyboard', color_override = '#123456' WHERE terminal_action_id = (SELECT terminal_action_id FROM terminal_action_built_in WHERE built_in_action = 'escape')")
        .execute(&pool).await.unwrap();
    sqlx::query("UPDATE terminal_control SET opacity_behavior = 'opaque', revision = 7 WHERE widget = 'keyboard_joystick'")
        .execute(&pool).await.unwrap();
    let placements = || {
        sqlx::query_as::<_, (i64, i64, i64, i64, f64, f64)>(
            "SELECT terminal_controls_id, keyboard_shown, position, terminal_control_id, x, y FROM terminal_control_placement ORDER BY 1, 2, 3",
        )
    };
    let controls = || {
        sqlx::query_as::<_, (i64, Option<String>, Option<i64>, String, i64)>(
            "SELECT terminal_control_id, widget, terminal_action_id, opacity_behavior, revision FROM terminal_control ORDER BY terminal_control_id",
        )
    };
    let placements_before = placements().fetch_all(&pool).await.unwrap();
    let controls_before = controls().fetch_all(&pool).await.unwrap();
    migrator.run(&pool).await.unwrap();
    assert_eq!(
        placements().fetch_all(&pool).await.unwrap(),
        placements_before
    );
    let controls_after = controls().fetch_all(&pool).await.unwrap();
    assert_eq!(&controls_after[..controls_before.len()], &controls_before);
    assert_eq!(controls_after.len(), controls_before.len() + 3);
    let appearance: (String, String, String) = sqlx::query_as("SELECT a.display_name, a.icon_id, a.color_override FROM terminal_action a JOIN terminal_action_built_in b USING (terminal_action_id) WHERE b.built_in_action = 'escape'")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(
        appearance,
        (
            "My escape".to_owned(),
            "keyboard".to_owned(),
            "#123456".to_owned()
        )
    );
    let actions: Vec<String> = sqlx::query_scalar("SELECT built_in_action FROM terminal_action_built_in WHERE built_in_action IN ('previous_project', 'next_project', 'previous_session', 'next_session') ORDER BY built_in_action")
        .fetch_all(&pool).await.unwrap();
    assert_eq!(actions, ["next_session", "previous_session"]);
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM terminal_control WHERE widget = 'session_navigation'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 1);
    let violations: Vec<(String, i64, String, i64)> = sqlx::query_as("PRAGMA foreign_key_check")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(violations, []);
}

#[tokio::test]
async fn session_navigation_upgrade_removes_project_controls_and_compacts_saved_placements() {
    let pool = navigation_pool_before_unification().await;
    let migrator = sqlx::migrate!("../mimux-migrator/migrations");
    migrator.run(&pool).await.unwrap();
    for table in ["cmd_palette_menu_entry", "terminal_keybar_action"] {
        let statement = match table {
            "cmd_palette_menu_entry" => {
                "SELECT position, built_in_action FROM cmd_palette_menu_entry JOIN terminal_action_built_in USING (terminal_action_id) WHERE cmd_palette_menu_id = 9000 ORDER BY position"
            }
            _ => {
                "SELECT position, built_in_action FROM terminal_keybar_action JOIN terminal_action_built_in USING (terminal_action_id) WHERE terminal_keybar_id = 9000 ORDER BY position"
            }
        };
        let entries: Vec<(i64, String)> = sqlx::query_as(statement).fetch_all(&pool).await.unwrap();
        assert_eq!(
            entries,
            [
                (0, "next_session".to_owned()),
                (1, "escape".to_owned()),
                (2, "previous_session".to_owned())
            ]
        );
    }
    let placements = || {
        sqlx::query_as::<_, (i64, String, f64, f64)>(
            "SELECT position, coalesce(widget, built_in_action), x, y FROM terminal_control_placement
             JOIN terminal_control USING (terminal_control_id)
             LEFT JOIN terminal_action_built_in USING (terminal_action_id)
             WHERE terminal_controls_id = 9000 AND keyboard_shown = ? ORDER BY position",
        )
    };
    for keyboard_shown in [false, true] {
        assert_eq!(
            placements()
                .bind(keyboard_shown)
                .fetch_all(&pool)
                .await
                .unwrap(),
            [
                (0, "session_navigation".to_owned(), 101.0, 201.0),
                (1, "next_session".to_owned(), 103.0, 203.0),
                (2, "previous_session".to_owned(), 105.0, 205.0),
                (3, "escape".to_owned(), 106.0, 206.0)
            ]
        );
    }
    let appearance: (String, i64) = sqlx::query_as("SELECT opacity_behavior, revision FROM terminal_control WHERE widget = 'session_navigation'")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(appearance, ("opaque".to_owned(), 7));
    let action_appearance: (String, String, String) = sqlx::query_as("SELECT display_name, icon_id, color_override FROM terminal_action JOIN terminal_action_built_in USING (terminal_action_id) WHERE built_in_action = 'next_session'")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(
        action_appearance,
        (
            "Advance".to_owned(),
            "chevron-right".to_owned(),
            "#123456".to_owned()
        )
    );
    let revision: i64 = sqlx::query_scalar(
        "SELECT revision FROM terminal_controls WHERE terminal_controls_id = 9000",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(revision, 2);
    assert_sql_rejected(&pool, "UPDATE terminal_control SET widget = 'project_navigation' WHERE widget = 'session_navigation'").await;
    assert_sql_rejected(&pool, "UPDATE terminal_action_built_in SET built_in_action = 'next_project' WHERE built_in_action = 'next_session'").await;
    let violations: Vec<(String, i64, String, i64)> = sqlx::query_as("PRAGMA foreign_key_check")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(violations, []);
    migrator.run(&pool).await.unwrap();
    assert_eq!(
        placements()
            .bind(false)
            .fetch_all(&pool)
            .await
            .unwrap()
            .len(),
        4
    );
}

async fn navigation_pool_before_unification() -> sqlx::SqlitePool {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    let migrator = sqlx::migrate!("../mimux-migrator/migrations");
    let previous = sqlx::migrate::Migrator::with_migrations(
        migrator
            .iter()
            .filter(|migration| migration.version < 11)
            .cloned()
            .collect(),
    );
    previous.run(&pool).await.unwrap();
    sqlx::raw_sql(
        "UPDATE terminal_control SET opacity_behavior = 'opaque', revision = 7 WHERE widget = 'session_navigation';
         UPDATE terminal_action SET display_name = 'Advance', icon_id = 'chevron-right', color_override = '#123456'
         WHERE terminal_action_id = (SELECT terminal_action_id FROM terminal_action_built_in WHERE built_in_action = 'next_session');
         INSERT INTO terminal_controls (terminal_controls_id, title) VALUES (9000, 'Navigation');
         INSERT INTO terminal_control_variant VALUES (9000, 0, 400, 800, 400, 800), (9000, 1, 400, 500, 400, 800);
         WITH targets(position, widget, action) AS (VALUES
             (0, 'project_navigation', NULL), (1, 'session_navigation', NULL),
             (2, NULL, 'next_project'), (3, NULL, 'next_session'),
             (4, NULL, 'previous_project'), (5, NULL, 'previous_session'), (6, NULL, 'escape'))
         INSERT INTO terminal_control_placement
         SELECT 9000, variant.keyboard_shown, targets.position, control.terminal_control_id, 100 + targets.position, 200 + targets.position
         FROM targets JOIN terminal_control AS control
         LEFT JOIN terminal_action_built_in AS action USING (terminal_action_id)
         JOIN terminal_control_variant AS variant ON variant.terminal_controls_id = 9000
         WHERE control.widget = targets.widget OR action.built_in_action = targets.action;
         INSERT INTO cmd_palette_menu VALUES (9000, 9000, 'Navigation', 'terminal');
         WITH targets(position, action) AS (VALUES
             (0, 'next_project'), (1, 'next_session'), (2, 'previous_project'), (3, 'escape'), (4, 'previous_session'))
         INSERT INTO cmd_palette_menu_entry (root_cmd_palette_menu_id, cmd_palette_menu_id, position, terminal_action_id)
         SELECT 9000, 9000, targets.position, action.terminal_action_id
         FROM targets JOIN terminal_action_built_in AS action ON action.built_in_action = targets.action;
         INSERT INTO terminal_keybar VALUES (9000, 'Navigation');
         INSERT INTO terminal_keybar_action (terminal_keybar_id, position, terminal_action_id)
         SELECT 9000, position, terminal_action_id FROM cmd_palette_menu_entry WHERE cmd_palette_menu_id = 9000;",
    )
    .execute(&pool)
    .await
    .unwrap();

    pool
}

#[tokio::test]
async fn quick_read_upgrade_preserves_all_files_for_existing_extension_lists() {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    let migrator = sqlx::migrate!("../mimux-migrator/migrations");
    let previous = sqlx::migrate::Migrator::with_migrations(
        migrator
            .iter()
            .filter(|migration| migration.version < 8)
            .cloned()
            .collect(),
    );
    previous.run(&pool).await.unwrap();
    for (id, extensions) in [
        ("AAA", "[]"),
        ("BBB", "[\"md\"]"),
        ("CCC", "[\"rs\",\"d.ts\"]"),
    ] {
        insert_project(&pool, id).await;
        sqlx::query("UPDATE project SET viewable_extensions = ? WHERE project_id = ?")
            .bind(extensions)
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
    }
    migrator.run(&pool).await.unwrap();
    let policies: Vec<(String, String)> = sqlx::query_as(
        "SELECT quick_read_mode, viewable_extensions FROM project ORDER BY project_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        policies,
        [
            ("all".to_owned(), "[]".to_owned()),
            ("all".to_owned(), "[\"md\"]".to_owned()),
            ("all".to_owned(), "[\"rs\",\"d.ts\"]".to_owned())
        ]
    );
    for invalid in ["", "unspecified", "unknown"] {
        assert!(
            sqlx::query("UPDATE project SET quick_read_mode = ?")
                .bind(invalid)
                .execute(&pool)
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn project_tabs_upgrade_merges_shared_profile_tabs() {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    let migrator = sqlx::migrate!("../mimux-migrator/migrations");
    let previous = sqlx::migrate::Migrator::with_migrations(
        migrator
            .iter()
            .filter(|migration| migration.version < 7)
            .cloned()
            .collect(),
    );
    previous.run(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO profile (name, position, appearance_color) VALUES \
         ('work', 0, '#f47700'), ('personal', 1, '#ef72a8')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
         VALUES ('MUX', 'Mimux', '/projects/mimux', 'mimux')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_id, position) \
         VALUES (1, 'MUX', 0), (2, 'MUX', 0)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO profile_terminal_tab (profile_id, project_id, session_name) \
         VALUES (1, 'MUX', 'mimux'), (2, 'MUX', 'mimux-1'), (2, 'MUX', 'mimux')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "WITH RECURSIVE numbers(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM numbers WHERE n < 15) \
         INSERT INTO project (project_id, display_name, directory, mux_session_name) \
         SELECT 'P' || char(64 + n), 'Extra ' || n, '/projects/extra_' || n, 'extra_' || n \
         FROM numbers",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_id, position) \
         SELECT 1, project_id, CAST(substr(mux_session_name, 7) AS INTEGER) \
         FROM project WHERE project_id LIKE 'P%'",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO profile_terminal_tab (profile_id, project_id, session_name) \
         SELECT 1, project_id, mux_session_name \
         FROM project WHERE project_id LIKE 'P%'",
    )
    .execute(&pool)
    .await
    .unwrap();

    migrator.run(&pool).await.unwrap();

    let tabs: Vec<(String, String)> = sqlx::query_as(
        "SELECT project_id, session_name FROM project_terminal_tab \
         WHERE project_id = 'MUX' ORDER BY session_name",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        tabs,
        [
            ("MUX".to_owned(), "mimux".to_owned()),
            ("MUX".to_owned(), "mimux-1".to_owned()),
        ]
    );
    let work_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM project_terminal_tab \
         JOIN profile_project USING (project_id) WHERE profile_id = 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(work_count, 16);
    let violations: Vec<(String, i64, String, i64)> = sqlx::query_as("PRAGMA foreign_key_check")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(violations, Vec::<(String, i64, String, i64)>::new());
}

#[tokio::test]
async fn tab_order_upgrade_keeps_the_order_clients_showed() {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    let migrator = sqlx::migrate!("../mimux-migrator/migrations");
    let previous = sqlx::migrate::Migrator::with_migrations(
        migrator
            .iter()
            .filter(|migration| migration.version < 15)
            .cloned()
            .collect(),
    );
    previous.run(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO project (project_id, display_name, directory, mux_session_name) VALUES \
         ('BAS', 'Base', '/projects/base', 'base'), \
         ('OTH', 'Other', '/projects/other', 'other')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO project_terminal_tab (project_id, host, session_name) VALUES \
         ('BAS', NULL, 'base-10'), ('BAS', 'zeta', 'base-1'), ('BAS', NULL, 'base-2'), \
         ('OTH', NULL, 'other-1'), ('BAS', 'alpha', 'base-3'), ('BAS', NULL, 'base'), \
         ('BAS', 'alpha', 'base-12'), ('BAS', NULL, 'base-1')",
    )
    .execute(&pool)
    .await
    .unwrap();

    migrator.run(&pool).await.unwrap();

    let tabs: Vec<(String, Option<String>, String, i64)> = sqlx::query_as(
        "SELECT project_id, host, session_name, position FROM project_terminal_tab \
         ORDER BY project_id, position",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let tab = |project: &str, host: Option<&str>, session: &str, position| {
        (
            project.to_owned(),
            host.map(ToOwned::to_owned),
            session.to_owned(),
            position,
        )
    };
    assert_eq!(
        tabs,
        [
            tab("BAS", None, "base", 0),
            tab("BAS", None, "base-1", 1),
            tab("BAS", None, "base-2", 2),
            tab("BAS", None, "base-10", 3),
            tab("BAS", Some("alpha"), "base-3", 4),
            tab("BAS", Some("alpha"), "base-12", 5),
            tab("BAS", Some("zeta"), "base-1", 6),
            tab("OTH", None, "other-1", 0),
        ]
    );
    assert_sql_rejected(
        &pool,
        "INSERT INTO project_terminal_tab (project_id, host, session_name, position) \
         VALUES ('BAS', NULL, 'base-4', 2)",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "INSERT INTO project_terminal_tab (project_id, host, session_name, position) \
         VALUES ('BAS', NULL, 'base-4', -1)",
    )
    .await;
    let violations: Vec<(String, i64, String, i64)> = sqlx::query_as("PRAGMA foreign_key_check")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(violations, []);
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

    assert!(database_path.exists());
    mimux_infra::db::check_database_ready(&pool).await.unwrap();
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
    migration_pool.close().await;

    let runtime_pool = mimux_infra::db::build_runtime_pool(&database_path)
        .await
        .unwrap();
    mimux_infra::db::check_database_ready(&runtime_pool)
        .await
        .unwrap();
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

    for stored in ["tmux", "zellij", "shell"] {
        sqlx::query("UPDATE system_settings SET terminal_shell_lifecycle = ?1")
            .bind(stored)
            .execute(&pool)
            .await
            .unwrap();
        let lifecycle: String =
            sqlx::query_scalar("SELECT terminal_shell_lifecycle FROM system_settings")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(lifecycle, stored);
    }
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

    assert!(matches!(error, sqlx::Error::Database(error) if error.is_foreign_key_violation()));
}

#[tokio::test]
async fn project_terminal_tabs_survive_profile_membership_changes_and_follow_project_lifetime() {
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
        "INSERT INTO project_terminal_tab (project_id, session_name, position) \
         VALUES ('AAA', 'shared', 0), ('AAA', 'custom-name', 1), ('BET', 'other', 0)",
    )
    .execute(&pool)
    .await
    .unwrap();

    assert_sql_rejected(
        &pool,
        "INSERT INTO project_terminal_tab (project_id, session_name, position) \
         VALUES ('AAA', 'shared', 2)",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "INSERT INTO project_terminal_tab (project_id, session_name, position) \
         VALUES ('UNKNOWN', 'foreign-project', 0)",
    )
    .await;

    sqlx::query("DELETE FROM profile_project WHERE profile_id = 1 AND project_id = 'AAA'")
        .execute(&pool)
        .await
        .unwrap();
    let tabs: Vec<(String, String)> = sqlx::query_as(
        "SELECT project_id, session_name FROM project_terminal_tab ORDER BY project_id, session_name",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        tabs,
        [
            ("AAA".to_owned(), "custom-name".to_owned()),
            ("AAA".to_owned(), "shared".to_owned()),
            ("BET".to_owned(), "other".to_owned())
        ]
    );

    sqlx::query("DELETE FROM project WHERE project_id = 'AAA'")
        .execute(&pool)
        .await
        .unwrap();
    let remaining: Vec<String> =
        sqlx::query_scalar("SELECT session_name FROM project_terminal_tab")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(remaining, ["other"]);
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
    assert_sql_rejected(&pool, "UPDATE terminal_action_key_combination SET key = 'enter', modifier = 'control' WHERE terminal_action_id = 1").await;
    sqlx::query("UPDATE terminal_action_key_combination SET key = 'page_down', modifier = 'control' WHERE terminal_action_id = 1").execute(&pool).await.unwrap();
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
