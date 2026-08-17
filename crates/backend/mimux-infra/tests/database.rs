#![cfg(test)]

use std::{fs, path::Path};

async fn migrated_pool(root: &Path) -> sqlx::SqlitePool {
    let pool = mimux_infra::db::build_pool(&mimux_infra::db::database_path_in(root))
        .await
        .unwrap();
    mimux_infra::db::migrate_database(&pool).await.unwrap();
    pool
}

const MIGRATION_FILES: [(&str, &str); 7] = [
    (
        "20260724000000_create_tab_profiles.sql",
        include_str!("../migrations/20260724000000_create_tab_profiles.sql"),
    ),
    (
        "20260726000000_add_tab_profile_all_files.sql",
        include_str!("../migrations/20260726000000_add_tab_profile_all_files.sql"),
    ),
    (
        "20260729000000_rename_profiles.sql",
        include_str!("../migrations/20260729000000_rename_profiles.sql"),
    ),
    (
        "20260730000000_add_profile_project_appearance.sql",
        include_str!("../migrations/20260730000000_add_profile_project_appearance.sql"),
    ),
    (
        "20260731000000_allow_lucide_project_icons.sql",
        include_str!("../migrations/20260731000000_allow_lucide_project_icons.sql"),
    ),
    (
        "20260809000000_use_project_ids_and_rgb_color_overrides.sql",
        include_str!("../migrations/20260809000000_use_project_ids_and_rgb_color_overrides.sql"),
    ),
    (
        "20260814000000_model_profile_file_filter.sql",
        include_str!("../migrations/20260814000000_model_profile_file_filter.sql"),
    ),
];

const SAVED_FILE_FILTER_MIGRATION_PREFIX_LEN: usize = 1;
const PROFILE_RENAME_MIGRATION_PREFIX_LEN: usize = 2;
const PROJECT_APPEARANCE_MIGRATION_PREFIX_LEN: usize = 3;
const PROJECT_IDENTITY_MIGRATION_PREFIX_LEN: usize = 5;

async fn pool_before_saved_file_filter_migrations(root: &Path) -> sqlx::SqlitePool {
    pool_with_migrations(
        root,
        &MIGRATION_FILES[..SAVED_FILE_FILTER_MIGRATION_PREFIX_LEN],
    )
    .await
}

async fn pool_before_profile_rename_migration(root: &Path) -> sqlx::SqlitePool {
    pool_with_migrations(
        root,
        &MIGRATION_FILES[..PROFILE_RENAME_MIGRATION_PREFIX_LEN],
    )
    .await
}

async fn pool_before_project_appearance_migration(root: &Path) -> sqlx::SqlitePool {
    pool_with_migrations(
        root,
        &MIGRATION_FILES[..PROJECT_APPEARANCE_MIGRATION_PREFIX_LEN],
    )
    .await
}

async fn pool_before_project_identity_migration(root: &Path) -> sqlx::SqlitePool {
    pool_with_migrations(
        root,
        &MIGRATION_FILES[..PROJECT_IDENTITY_MIGRATION_PREFIX_LEN],
    )
    .await
}

async fn pool_before_cmd_palette_actions_migration(root: &Path) -> sqlx::SqlitePool {
    pool_with_migrations(root, &MIGRATION_FILES).await
}

async fn pool_with_migrations(root: &Path, migration_files: &[(&str, &str)]) -> sqlx::SqlitePool {
    let pool = mimux_infra::db::build_pool(&mimux_infra::db::database_path_in(root))
        .await
        .unwrap();
    let migrations = root.join("migrations");
    fs::create_dir(&migrations).unwrap();
    for (name, contents) in migration_files {
        fs::write(migrations.join(name), contents).unwrap();
    }
    sqlx::migrate::Migrator::new(migrations)
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    pool
}

async fn assert_sql_rejected(pool: &sqlx::SqlitePool, statement: &'static str) {
    assert!(
        sqlx::query(statement).execute(pool).await.is_err(),
        "statement unexpectedly succeeded: {statement}"
    );
}

#[test]
fn database_path_uses_the_application_name() {
    assert_eq!(
        mimux_infra::db::database_path_in(Path::new("/data")),
        std::path::PathBuf::from("/data/mimux/mimux.db")
    );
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
async fn profile_file_filter_defaults_to_profile_projects_after_upgrade_and_insert() {
    let directory = tempfile::tempdir().unwrap();
    let pool = pool_before_saved_file_filter_migrations(directory.path()).await;
    sqlx::query("INSERT INTO tab_profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();

    mimux_infra::db::migrate_database(&pool).await.unwrap();

    let migrated_filter: String =
        sqlx::query_scalar("SELECT file_filter FROM profile WHERE name = 'work'")
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query("INSERT INTO profile (name, position) VALUES ('personal', 1)")
        .execute(&pool)
        .await
        .unwrap();
    let inserted_filter: String =
        sqlx::query_scalar("SELECT file_filter FROM profile WHERE name = 'personal'")
            .fetch_one(&pool)
            .await
            .unwrap();

    assert_eq!(migrated_filter, "profile_projects");
    assert_eq!(inserted_filter, "profile_projects");
    assert!(
        sqlx::query("UPDATE profile SET file_filter = 'restricted' WHERE name = 'work'")
            .execute(&pool)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn profile_rename_preserves_profiles_projects_and_active_state() {
    let directory = tempfile::tempdir().unwrap();
    let pool = pool_before_profile_rename_migration(directory.path()).await;
    sqlx::query(
        "INSERT INTO tab_profile (name, position, all_files_enabled) \
         VALUES ('work', 0, 1), ('personal', 1, 0)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO tab_profile_tab (tab_profile_id, session_name, position) \
         VALUES (1, 'mux', 0), (1, 'arc', 1)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE tab_profile_state \
         SET tab_profile_id_active = 1 \
         WHERE tab_profile_state_id = 1",
    )
    .execute(&pool)
    .await
    .unwrap();

    mimux_infra::db::migrate_database(&pool).await.unwrap();

    let profiles: Vec<(String, i64, String)> =
        sqlx::query_as("SELECT name, position, file_filter FROM profile ORDER BY position")
            .fetch_all(&pool)
            .await
            .unwrap();
    let projects: Vec<(String, i64)> =
        sqlx::query_as("SELECT project_id, position FROM profile_project ORDER BY position")
            .fetch_all(&pool)
            .await
            .unwrap();
    let active_profile: String = sqlx::query_scalar(
        "SELECT profile.name \
         FROM profile_state \
         JOIN profile ON profile.profile_id = profile_state.active_profile_id \
         WHERE profile_state.profile_state_id = 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    assert_eq!(
        profiles,
        vec![
            ("work".into(), 0, "all_files".into()),
            ("personal".into(), 1, "profile_projects".into()),
        ]
    );
    assert_eq!(projects, vec![("MUX".into(), 0), ("LOM".into(), 1)]);
    assert_eq!(active_profile, "work");
}

#[tokio::test]
async fn profile_project_rejects_an_unknown_profile() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;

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
async fn project_appearance_upgrade_preserves_existing_default_as_an_override() {
    let directory = tempfile::tempdir().unwrap();
    let pool = pool_before_project_appearance_migration(directory.path()).await;
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_session_name, position) \
         VALUES (1, 'OLD', 0)",
    )
    .execute(&pool)
    .await
    .unwrap();

    mimux_infra::db::migrate_database(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_id, position) \
         VALUES (1, 'NEW', 1)",
    )
    .execute(&pool)
    .await
    .unwrap();

    let appearances: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT appearance_icon, appearance_color \
         FROM profile_project ORDER BY position",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        appearances,
        [
            ("folder-git-2".into(), Some("#f47700".into())),
            ("folder-git-2".into(), None),
        ]
    );
    assert!(
        sqlx::query(
            "UPDATE profile_project SET appearance_color = 'beige' \
             WHERE project_id = 'NEW'",
        )
        .execute(&pool)
        .await
        .is_err()
    );
}

#[tokio::test]
async fn project_identity_upgrade_preserves_named_colors_as_rgb_overrides() {
    let directory = tempfile::tempdir().unwrap();
    let pool = pool_before_project_identity_migration(directory.path()).await;
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();
    for (position, (project, color)) in [
        ("or", "orange"),
        ("pnk", "pink"),
        ("red", "red"),
        ("amb", "amber"),
        ("lim", "lime"),
        ("grn", "green"),
        ("tea", "teal"),
        ("cyn", "cyan"),
        ("blu", "blue"),
        ("vio", "violet"),
    ]
    .into_iter()
    .enumerate()
    {
        sqlx::query(
            "INSERT INTO profile_project \
             (profile_id, project_session_name, position, appearance_color) \
             VALUES (1, ?1, ?2, ?3)",
        )
        .bind(project)
        .bind(i64::try_from(position).unwrap())
        .bind(color)
        .execute(&pool)
        .await
        .unwrap();
    }

    mimux_infra::db::migrate_database(&pool).await.unwrap();

    let projects: Vec<(String, String)> = sqlx::query_as(
        "SELECT project_id, appearance_color FROM profile_project ORDER BY position",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        projects,
        [
            ("OR".into(), "#f47700".into()),
            ("PNK".into(), "#ef72a8".into()),
            ("RED".into(), "#ef625c".into()),
            ("AMB".into(), "#e6a23c".into()),
            ("LIM".into(), "#9ac53f".into()),
            ("GRN".into(), "#49ae68".into()),
            ("TEA".into(), "#39a89f".into()),
            ("CYN".into(), "#47b7cf".into()),
            ("BLU".into(), "#628ee8".into()),
            ("VIO".into(), "#9a7be8".into()),
        ]
    );
}

#[tokio::test]
async fn project_identity_upgrade_discards_sessions_without_valid_project_ids() {
    let directory = tempfile::tempdir().unwrap();
    let pool = pool_before_project_identity_migration(directory.path()).await;
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();
    for (position, project) in ["sample-project", "arc", "LOM", "x", "a1"]
        .into_iter()
        .enumerate()
    {
        sqlx::query(
            "INSERT INTO profile_project (profile_id, project_session_name, position) \
             VALUES (1, ?1, ?2)",
        )
        .bind(project)
        .bind(i64::try_from(position).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    }

    mimux_infra::db::migrate_database(&pool).await.unwrap();

    let projects: Vec<(String, i64)> =
        sqlx::query_as("SELECT project_id, position FROM profile_project ORDER BY position")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(projects, [("LOM".into(), 0)]);
}

#[tokio::test]
async fn new_profile_projects_start_without_a_color_override() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_id, position) \
         VALUES (1, 'LOM', 0)",
    )
    .execute(&pool)
    .await
    .unwrap();

    let color: Option<String> =
        sqlx::query_scalar("SELECT appearance_color FROM profile_project WHERE project_id = 'LOM'")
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
        sqlx::query("INSERT INTO profile (name, position) VALUES ('personal', 0)")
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
async fn cmd_palette_action_migration_seeds_fixed_kinds_and_reusable_chords() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;

    let kinds: Vec<String> = sqlx::query_scalar(
        "SELECT cmd_palette_action_kind FROM cmd_palette_action_kind ORDER BY 1",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let actions: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT display_name, keypress_key, keypress_modifier \
         FROM cmd_palette_action ORDER BY cmd_palette_action_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();

    assert_eq!(kinds, ["keypress", "text"]);
    assert_eq!(
        actions,
        [
            ("Reverse search".into(), "r".into(), Some("control".into())),
            ("Clear terminal".into(), "l".into(), Some("control".into())),
            ("Suspend".into(), "z".into(), Some("control".into())),
            ("End of file".into(), "d".into(), Some("control".into())),
            ("Pipe".into(), "|".into(), None),
        ]
    );
}

#[tokio::test]
async fn cmd_palette_action_rows_enforce_kind_specific_payloads() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;

    sqlx::query(
        "INSERT INTO cmd_palette_action (\
             cmd_palette_action_kind, display_name, icon_id, keypress_key, keypress_modifier\
         ) VALUES ('keypress', 'Valid keypress', 'keyboard', 'w', 'alt')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO cmd_palette_action (\
             cmd_palette_action_kind, display_name, icon_id, terminal_text\
         ) VALUES ('text', 'Valid text', 'text-cursor-input', 'Olá mundo')",
    )
    .execute(&pool)
    .await
    .unwrap();

    assert_sql_rejected(
        &pool,
        "INSERT INTO cmd_palette_action (\
             cmd_palette_action_kind, display_name, icon_id, keypress_key, terminal_text\
         ) VALUES ('keypress', 'Invalid', 'terminal', 'w', 'also text')",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "INSERT INTO cmd_palette_action (\
             cmd_palette_action_kind, display_name, icon_id, keypress_key, keypress_modifier\
         ) VALUES ('keypress', 'Invalid control', 'terminal', '|', 'control')",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "INSERT INTO cmd_palette_action (\
             cmd_palette_action_kind, display_name, icon_id, terminal_text\
         ) VALUES ('text', 'Invalid text', 'terminal', char(10))",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "INSERT INTO cmd_palette_action (\
             cmd_palette_action_kind, display_name, icon_id, terminal_text\
         ) VALUES ('text', 'Invalid C1 text', 'terminal', char(133))",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "UPDATE cmd_palette_action SET terminal_text = char(133) \
         WHERE display_name = 'Valid text'",
    )
    .await;
}

#[tokio::test]
async fn cmd_palette_labels_reject_control_characters() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;

    assert_sql_rejected(
        &pool,
        "INSERT INTO cmd_palette_action (\
             cmd_palette_action_kind, display_name, icon_id, terminal_text\
         ) VALUES ('text', 'Invalid' || char(133), 'terminal', 'pwd')",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "UPDATE cmd_palette_action SET display_name = 'Invalid' || char(133) \
         WHERE display_name = 'Pipe'",
    )
    .await;
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO cmd_palette_menu (profile_id, display_name, icon_id) \
         VALUES (1, 'Main', 'circle-dot')",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert_sql_rejected(
        &pool,
        "INSERT INTO cmd_palette_menu (profile_id, display_name, icon_id) \
         VALUES (1, 'Invalid' || char(133), 'circle-dot')",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "UPDATE cmd_palette_menu SET display_name = 'Invalid' || char(133) \
         WHERE display_name = 'Main'",
    )
    .await;
}

#[tokio::test]
async fn cmd_palette_action_migration_backfills_a_profile_owned_root_menu() {
    let directory = tempfile::tempdir().unwrap();
    let pool = pool_before_cmd_palette_actions_migration(directory.path()).await;
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();

    mimux_infra::db::migrate_database(&pool).await.unwrap();

    let root: (String, String) = sqlx::query_as(
        "SELECT cmd_palette_menu.display_name, cmd_palette_menu.icon_id \
         FROM profile_cmd_palette \
         JOIN cmd_palette_menu USING (cmd_palette_menu_id) \
         WHERE profile_cmd_palette.profile_id = 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let targets: Vec<String> = sqlx::query_scalar(
        "SELECT built_in_action FROM cmd_palette_menu_entry \
         WHERE built_in_action IS NOT NULL ORDER BY position",
    )
    .fetch_all(&pool)
    .await
    .unwrap();

    assert_eq!(root, ("Main".into(), "circle-dot".into()));
    assert_eq!(
        targets,
        [
            "open_terminal_picker",
            "paste_clipboard",
            "begin_selection",
            "open_settings",
            "cycle_theme",
            "reconnect",
        ]
    );
}

#[tokio::test]
async fn cmd_palette_menu_entries_reject_cross_profile_edges_and_cycles() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0), ('home', 1)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO cmd_palette_menu (profile_id, display_name, icon_id) \
         VALUES (1, 'Root', 'circle-dot'), (1, 'Tools', 'wrench'), (2, 'Other', 'house')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO cmd_palette_menu_entry (\
             profile_id, cmd_palette_menu_id, position, child_cmd_palette_menu_id\
         ) VALUES (1, 1, 0, 2)",
    )
    .execute(&pool)
    .await
    .unwrap();

    assert_sql_rejected(
        &pool,
        "INSERT INTO cmd_palette_menu_entry (\
             profile_id, cmd_palette_menu_id, position, child_cmd_palette_menu_id\
         ) VALUES (1, 2, 0, 3)",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "INSERT INTO cmd_palette_menu_entry (\
             profile_id, cmd_palette_menu_id, position, child_cmd_palette_menu_id\
         ) VALUES (1, 2, 0, 1)",
    )
    .await;
}
