//! Migrations that carry an older database's rows into the current schema.

use super::*;

#[tokio::test]
async fn box_sync_upgrade_enables_existing_projects_and_new_projects_inherit() {
    let directory = tempfile::tempdir().unwrap();
    let path = mimux_infra::db::database_path_in(directory.path());
    let pool = mimux_infra::db::build_migration_pool(&path).await.unwrap();
    sqlx::migrate!("../mimux-migrator/migrations")
        .run(&pool)
        .await
        .unwrap();
    let git = sqlx::migrate!("../mimux-migrator/migrations_git");
    let mut previous = sqlx::migrate::Migrator::with_migrations(
        git.iter()
            .filter(|migration| migration.version < 3)
            .cloned()
            .collect(),
    );
    previous.dangerous_set_table_name("_sqlx_migrations_git");
    previous.run(&pool).await.unwrap();
    sqlx::query("INSERT INTO git_project_settings (project_id) VALUES ('ALP'), ('BET')")
        .execute(&pool)
        .await
        .unwrap();

    mimux_infra::db::migrate_database(&path, &pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO git_project_settings (project_id) VALUES ('GAM')")
        .execute(&pool)
        .await
        .unwrap();
    mimux_infra::db::migrate_database(&path, &pool)
        .await
        .unwrap();
    let overrides: Vec<(String, bool)> =
        sqlx::query_as("SELECT project_id, enabled FROM git_project_box_sync ORDER BY project_id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        overrides,
        [("ALP".to_owned(), true), ("BET".to_owned(), true)]
    );

    sqlx::query("DELETE FROM git_project_settings WHERE project_id = 'ALP'")
        .execute(&pool)
        .await
        .unwrap();
    let remaining: Vec<String> = sqlx::query_scalar("SELECT project_id FROM git_project_box_sync")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(remaining, ["BET"]);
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
    let placements_after: Vec<_> = placements()
        .fetch_all(&pool)
        .await
        .unwrap()
        .into_iter()
        .filter(|placement| {
            placements_before
                .iter()
                .any(|before| before.0 == placement.0)
        })
        .collect();
    assert_eq!(placements_after, placements_before);
    let controls_after = controls().fetch_all(&pool).await.unwrap();
    assert_eq!(&controls_after[..controls_before.len()], &controls_before);
    assert_eq!(
        controls_after.len(),
        controls_before.len() + 4 + 2 + 20,
        "session navigation's three controls, the tasks toggle's, the two tool toggles', and the \
         tools' twenty key actions'"
    );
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

/// The built-in actions, by ID, before and after migration `version` runs on a database migrated
/// to just before it, with the database after it.
async fn built_in_actions_across(
    version: i64,
) -> (Vec<(i64, String)>, Vec<(i64, String)>, sqlx::SqlitePool) {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    let migrator = sqlx::migrate!("../mimux-migrator/migrations");
    let through = |last: i64| {
        sqlx::migrate::Migrator::with_migrations(
            migrator
                .iter()
                .filter(|migration| migration.version <= last)
                .cloned()
                .collect(),
        )
    };
    through(version - 1).run(&pool).await.unwrap();
    let built_ins = || {
        sqlx::query_as::<_, (i64, String)>(
            "SELECT terminal_action_id, built_in_action FROM terminal_action_built_in ORDER BY 1",
        )
    };
    let before = built_ins().fetch_all(&pool).await.unwrap();
    through(version).run(&pool).await.unwrap();
    let after = built_ins().fetch_all(&pool).await.unwrap();
    (before, after, pool)
}

async fn placeable_built_ins(pool: &sqlx::SqlitePool, names: &[&str]) -> Vec<String> {
    let mut placeable = Vec::new();
    for name in names {
        let controls: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM terminal_control JOIN terminal_action_built_in USING (terminal_action_id) WHERE built_in_action = ?1",
        )
        .bind(name)
        .fetch_one(pool)
        .await
        .unwrap();
        if controls == 1 {
            placeable.push((*name).to_owned());
        }
    }
    placeable
}

async fn built_in_replica_triggers(pool: &sqlx::SqlitePool) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM sqlite_master WHERE type = 'trigger' AND tbl_name = 'terminal_action_built_in'",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn tasks_action_upgrade_adds_a_placeable_built_in_and_keeps_the_others() {
    let (before, after, pool) = built_in_actions_across(22).await;

    assert_eq!(&after[..before.len()], &before);
    assert_eq!(after.len(), before.len() + 1);
    assert_eq!(after.last().unwrap().1, "toggle_tasks");
    assert_eq!(
        placeable_built_ins(&pool, &["toggle_tasks"]).await,
        ["toggle_tasks"],
        "the action is a control the arrangement can place"
    );
    assert_eq!(
        built_in_replica_triggers(&pool).await,
        1,
        "the rebuilt table still announces its rows to replicas"
    );
}

#[tokio::test]
async fn tool_actions_upgrade_adds_a_placeable_built_in_per_tool_and_keeps_the_others() {
    let (before, after, pool) = built_in_actions_across(23).await;

    assert_eq!(&after[..before.len()], &before);
    let added: Vec<_> = after[before.len()..]
        .iter()
        .map(|(_, name)| name.as_str())
        .collect();
    assert_eq!(added, ["toggle_pwf", "toggle_gtl"]);
    assert_eq!(
        placeable_built_ins(&pool, &["toggle_pwf", "toggle_gtl"]).await,
        ["toggle_pwf", "toggle_gtl"],
        "each action is a control the arrangement can place"
    );
    assert_eq!(
        built_in_replica_triggers(&pool).await,
        1,
        "the rebuilt table still announces its rows to replicas"
    );
}
