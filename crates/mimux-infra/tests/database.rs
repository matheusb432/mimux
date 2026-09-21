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
    assert_eq!(version_count, 3);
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
            (2, "profile terminal layout".to_owned()),
            (3, "remove add session action".to_owned())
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
async fn profile_layout_migration_preserves_existing_profiles_and_projects() {
    let directory = tempfile::tempdir().unwrap();
    let history = tempfile::tempdir().unwrap();
    std::fs::write(
        history.path().join("0001_initial_schema.sql"),
        include_str!("../../mimux-migrator/migrations/0001_initial_schema.sql"),
    )
    .unwrap();
    let path = mimux_infra::db::database_path_in(directory.path());
    let pool = mimux_infra::db::build_migration_pool(&path).await.unwrap();
    sqlx::migrate::Migrator::new(history.path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    insert_project(&pool, "UPG").await;
    sqlx::query("INSERT INTO profile (profile_id, name, position) VALUES (1, 'Existing work', 0)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_id, position) VALUES (1, 'UPG', 0)",
    )
    .execute(&pool)
    .await
    .unwrap();

    mimux_infra::db::migrate_database(&path, &pool)
        .await
        .unwrap();
    let profile: (String, Option<i64>) =
        sqlx::query_as("SELECT name, terminal_layout_id FROM profile WHERE profile_id = 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(profile, ("Existing work".to_owned(), None));
    let membership: (String, i64) =
        sqlx::query_as("SELECT project_id, position FROM profile_project WHERE profile_id = 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(membership, ("UPG".to_owned(), 0));
    mimux_infra::db::check_database_ready(&pool).await.unwrap();
}

async fn customize_add_session_action_surfaces(pool: &sqlx::SqlitePool) {
    for statement in [
        "INSERT INTO cmd_palette_menu (
            cmd_palette_menu_id, root_cmd_palette_menu_id, display_name, icon_id
         ) VALUES
            (20, 20, 'Upgrade menu', 'circle-dot'),
            (21, 20, 'Upgrade submenu', 'wrench')",
        "INSERT INTO cmd_palette_menu_entry (
            root_cmd_palette_menu_id, cmd_palette_menu_id, position, terminal_action_id
         ) VALUES
            (20, 20, 0, 6),
            (20, 20, 1, 19),
            (20, 20, 3, 20)",
        "INSERT INTO cmd_palette_menu_entry (
            root_cmd_palette_menu_id, cmd_palette_menu_id, position, child_cmd_palette_menu_id
         ) VALUES (20, 20, 2, 21)",
        "INSERT INTO terminal_keybar (terminal_keybar_id, title) VALUES (20, 'Upgrade bar')",
        "INSERT INTO terminal_keybar_action (
            terminal_keybar_id, position, terminal_action_id
         ) VALUES (20, 0, 6), (20, 1, 19), (20, 2, 7)",
        "INSERT INTO terminal_controls (terminal_controls_id, title) VALUES (20, 'Upgrade controls')",
        "INSERT INTO terminal_control_variant VALUES
            (20, 0, 390.0, 520.0, 390.0, 844.0),
            (20, 1, 390.0, 256.0, 390.0, 844.0)",
        "INSERT INTO terminal_control_placement VALUES
            (20, 0, 0, 1, 8.0, 208.0),
            (20, 0, 1, 25, 64.0, 208.0),
            (20, 0, 2, 4, 316.0, 208.0)",
    ] {
        sqlx::query(statement).execute(pool).await.unwrap();
    }
}

async fn assert_add_session_action_retired(pool: &sqlx::SqlitePool) {
    let retired_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM terminal_action_built_in WHERE built_in_action = 'create_project_session'",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(retired_count, 0);
    let menu: Vec<(i64, Option<String>, Option<i64>)> = sqlx::query_as(
        "SELECT entry.position, action.built_in_action, entry.child_cmd_palette_menu_id
         FROM cmd_palette_menu_entry AS entry
         LEFT JOIN terminal_action_built_in AS action USING (terminal_action_id)
         WHERE entry.cmd_palette_menu_id = 20
         ORDER BY entry.position",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(
        menu,
        [
            (0, Some("escape".to_owned()), None),
            (1, None, Some(21)),
            (2, Some("paste_clipboard".to_owned()), None),
        ]
    );
    let keybar: Vec<(i64, String)> = sqlx::query_as(
        "SELECT placement.position, action.built_in_action
         FROM terminal_keybar_action AS placement
         JOIN terminal_action_built_in AS action USING (terminal_action_id)
         WHERE placement.terminal_keybar_id = 20
         ORDER BY placement.position",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(keybar, [(0, "escape".to_owned()), (1, "tab".to_owned())]);
    let controls: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT position, terminal_control_id
         FROM terminal_control_placement
         WHERE terminal_controls_id = 20 AND keyboard_shown = 0
         ORDER BY position",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(controls, [(0, 1), (1, 4)]);
}

#[tokio::test]
async fn add_session_action_migration_prunes_and_compacts_customized_surfaces() {
    let directory = tempfile::tempdir().unwrap();
    let history = tempfile::tempdir().unwrap();
    for (name, contents) in [
        (
            "0001_initial_schema.sql",
            include_str!("../../mimux-migrator/migrations/0001_initial_schema.sql"),
        ),
        (
            "0002_profile_terminal_layout.sql",
            include_str!("../../mimux-migrator/migrations/0002_profile_terminal_layout.sql"),
        ),
    ] {
        std::fs::write(history.path().join(name), contents).unwrap();
    }
    let path = mimux_infra::db::database_path_in(directory.path());
    let pool = mimux_infra::db::build_migration_pool(&path).await.unwrap();
    sqlx::migrate::Migrator::new(history.path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();

    customize_add_session_action_surfaces(&pool).await;
    mimux_infra::db::migrate_database(&path, &pool)
        .await
        .unwrap();

    assert_add_session_action_retired(&pool).await;
    mimux_infra::db::check_database_ready(&pool).await.unwrap();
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
