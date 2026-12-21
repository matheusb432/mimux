#![cfg(test)]

//! Upgrading a replicating box seeds each tool's default layout under the shared IDs every box
//! gives it, at a version any edit outranks, and seeds nothing a peer already sent or deleted.

use std::path::Path;

const MIGRATIONS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../mimux-migrator/migrations");
/// The last migration before tools have layouts.
const TOOL_LAYOUTS_PREVIOUS: i64 = 23;
const PWF_LAYOUT: &str = "8fde37408611a3ef759fc126b1977851";
const GTL_KEYBAR: &str = "f8b19c8131b2985a58f4c698a2e93350";
const GTL_PUSH: &str = "587c299ea51577835e3331d09b6b5889";

/// A replicating box migrated to just before tools' layouts, where `statements` ran, then
/// migrated the rest of the way.
async fn upgraded_database(path: &Path, statements: &[String]) -> sqlx::SqlitePool {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(path)
                .create_if_missing(true)
                .foreign_keys(true),
        )
        .await
        .unwrap();
    let migrator = sqlx::migrate::Migrator::new(Path::new(MIGRATIONS))
        .await
        .unwrap();
    let mut previous = sqlx::migrate::Migrator::new(Path::new(MIGRATIONS))
        .await
        .unwrap();
    previous.migrations = migrator
        .migrations
        .iter()
        .filter(|migration| migration.version <= TOOL_LAYOUTS_PREVIOUS)
        .cloned()
        .collect::<Vec<_>>()
        .into();
    previous.run(&pool).await.unwrap();
    for statement in [
        "INSERT INTO local_machine (local_machine_id, name) VALUES (1, 'tower')",
        "INSERT INTO replica_store (replica_store_id, incarnation, sync_rev, clock_hlc) \
         VALUES (1, 7, 10, 1000)",
    ]
    .into_iter()
    .map(str::to_owned)
    .chain(statements.iter().cloned())
    {
        sqlx::raw_sql(sqlx::AssertSqlSafe(statement))
            .execute(&pool)
            .await
            .unwrap();
    }
    migrator.run(&pool).await.unwrap();
    pool
}

/// Each tool with the title of its layout, if it has one.
async fn tool_layouts(pool: &sqlx::SqlitePool) -> Vec<(String, Option<String>)> {
    sqlx::query_as(
        "SELECT tool.terminal_tool, layout.title FROM terminal_tool_layout AS tool \
         LEFT JOIN terminal_layout AS layout USING (terminal_layout_id) ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn gtl_keybar_keys(pool: &sqlx::SqlitePool) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT combination.key FROM terminal_keybar_action AS placed \
         JOIN terminal_keybar AS keybar USING (terminal_keybar_id) \
         JOIN terminal_action_key_combination AS combination USING (terminal_action_id) \
         WHERE keybar.shared_id = ?1 ORDER BY placed.position",
    )
    .bind(GTL_KEYBAR)
    .fetch_all(pool)
    .await
    .unwrap()
}

/// Each tool layout's surfaces with the built-in action placed first there.
async fn leading_built_ins(pool: &sqlx::SqlitePool) -> Vec<(String, String, String)> {
    sqlx::query_as(
        "SELECT layout.title, 'keybar', built_in.built_in_action FROM terminal_layout AS layout \
         JOIN terminal_keybar_action AS placed USING (terminal_keybar_id) \
         JOIN terminal_action_built_in AS built_in USING (terminal_action_id) \
         WHERE layout.title IN ('pwf', 'gtl') AND placed.position = 0 \
         UNION ALL \
         SELECT layout.title, 'menu', built_in.built_in_action FROM terminal_layout AS layout \
         JOIN cmd_palette_menu_entry AS entry \
             ON entry.cmd_palette_menu_id = layout.cmd_palette_menu_id \
         JOIN terminal_action_built_in AS built_in USING (terminal_action_id) \
         WHERE layout.title IN ('pwf', 'gtl') AND entry.position = 0 \
         ORDER BY 1, 2 DESC",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn each_tool_gets_its_default_layout_at_a_version_any_edit_outranks() {
    let directory = tempfile::tempdir().unwrap();
    let pool = upgraded_database(&directory.path().join("mimux.db"), &[]).await;

    assert_eq!(
        tool_layouts(&pool).await,
        [
            ("gtl".to_owned(), Some("gtl".to_owned())),
            ("pwf".to_owned(), Some("pwf".to_owned()))
        ]
    );
    assert_eq!(
        gtl_keybar_keys(&pool).await,
        ["escape", "[", "]", "s", "p", "enter", "r"]
    );
    assert_eq!(
        leading_built_ins(&pool).await,
        [
            ("gtl".to_owned(), "menu".to_owned(), "toggle_pwf".to_owned()),
            (
                "gtl".to_owned(),
                "keybar".to_owned(),
                "toggle_gtl".to_owned()
            ),
            ("pwf".to_owned(), "menu".to_owned(), "toggle_gtl".to_owned()),
            (
                "pwf".to_owned(),
                "keybar".to_owned(),
                "toggle_pwf".to_owned()
            ),
        ],
        "each tool's keybar starts with its own action and its menu with the other tool's"
    );
    let seeded: Vec<(String, i64, String)> = sqlx::query_as(
        "SELECT kind, version_hlc, version_machine FROM replica_record \
         WHERE (kind, key) IN (VALUES ('core.terminal_layout', ?1), \
             ('core.terminal_tool_layout', 'pwf'), ('core.terminal_action', ?2)) ORDER BY kind",
    )
    .bind(PWF_LAYOUT)
    .bind(GTL_PUSH)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        seeded,
        [
            ("core.terminal_action".to_owned(), 1, "tower".to_owned()),
            ("core.terminal_layout".to_owned(), 1, "tower".to_owned()),
            (
                "core.terminal_tool_layout".to_owned(),
                1,
                "tower".to_owned()
            ),
        ]
    );
    let newer: i64 =
        sqlx::query_scalar("SELECT count(*) FROM replica_record WHERE version_hlc <> 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        newer, 0,
        "every record the upgrade stamped takes the seed's version"
    );
}

#[tokio::test]
async fn an_aggregate_a_peer_deleted_or_a_label_in_use_is_not_seeded() {
    let directory = tempfile::tempdir().unwrap();
    let pool = upgraded_database(
        &directory.path().join("mimux.db"),
        &[
            format!(
                "INSERT INTO replica_record \
                 (kind, key, version_hlc, version_machine, sync_rev, deleted) \
                 VALUES ('core.terminal_layout', '{PWF_LAYOUT}', 5, 'gus', 1, 1)"
            ),
            "BEGIN; \
             INSERT INTO terminal_action (terminal_action_kind, display_name, icon_id) \
             VALUES ('text', 'gtl push', 'upload'); \
             INSERT INTO terminal_action_text (terminal_action_id, terminal_text, submit) \
             VALUES (last_insert_rowid(), 'git push', 1); \
             COMMIT;"
                .to_owned(),
        ],
    )
    .await;

    assert_eq!(
        tool_layouts(&pool).await,
        [
            ("gtl".to_owned(), Some("gtl".to_owned())),
            ("pwf".to_owned(), None)
        ]
    );
    let tombstone: (i64, String, bool) = sqlx::query_as(
        "SELECT version_hlc, version_machine, deleted FROM replica_record \
         WHERE kind = 'core.terminal_layout' AND key = ?1",
    )
    .bind(PWF_LAYOUT)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(tombstone, (5, "gus".to_owned(), true));
    assert_eq!(
        gtl_keybar_keys(&pool).await,
        ["escape", "[", "]", "s", "enter", "r"]
    );
    let seeded_push: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM terminal_action WHERE shared_id = ?1)")
            .bind(GTL_PUSH)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!seeded_push);
}

#[tokio::test]
async fn mobile_layout_is_available_without_replacing_the_selected_layout() {
    let directory = tempfile::tempdir().unwrap();
    let pool = upgraded_database(
        &directory.path().join("mimux.db"),
        &["UPDATE terminal_layout SET title = 'Workshop' WHERE terminal_layout_id = 1".to_owned()],
    )
    .await;
    let selected: String = sqlx::query_scalar(
        "SELECT title FROM terminal_layout JOIN system_settings \
         ON terminal_layout_id = default_terminal_layout_id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(selected, "Workshop");

    let keys: Vec<String> = sqlx::query_scalar(
        "SELECT coalesce(built_in_action, modifier || '+' || key) FROM terminal_layout \
         JOIN terminal_keybar_action USING (terminal_keybar_id) \
         LEFT JOIN terminal_action_key_combination USING (terminal_action_id) \
         LEFT JOIN terminal_action_built_in USING (terminal_action_id) \
         WHERE title = 'Mobile' ORDER BY position",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        keys,
        [
            "alt+w",
            "toggle_gtl",
            "control+j",
            "escape",
            "tab",
            "control",
            "alt",
            "home",
            "end",
            "paste_clipboard"
        ]
    );

    let controls: Vec<(bool, String)> = sqlx::query_as(
        "SELECT keyboard_shown, coalesce(widget, built_in_action, modifier || '+' || key, key) \
         FROM terminal_controls JOIN terminal_control_placement USING (terminal_controls_id) \
         JOIN terminal_control USING (terminal_control_id) \
         LEFT JOIN terminal_action_key_combination USING (terminal_action_id) \
         LEFT JOIN terminal_action_built_in USING (terminal_action_id) \
         WHERE title = 'Mobile' ORDER BY keyboard_shown, position",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(controls.contains(&(true, "arrow_keys".to_owned())));
    for shortcut in ["toggle_gtl", "alt+w", "enter"] {
        assert!(controls.contains(&(false, shortcut.to_owned())));
    }
}

#[tokio::test]
async fn mobile_seed_respects_an_existing_shortcut_and_a_peer_deletion() {
    for statement in [
        "UPDATE terminal_action SET display_name = 'Mobile Alt+W' WHERE display_name = 'Pipe'",
        "INSERT INTO replica_record (kind, key, version_hlc, version_machine, sync_rev, deleted) \
         VALUES ('core.terminal_layout', '282464e804f64cf69c39cd940b5c53ae', 5, 'gus', 1, 1)",
    ] {
        let directory = tempfile::tempdir().unwrap();
        let pool =
            upgraded_database(&directory.path().join("mimux.db"), &[statement.to_owned()]).await;
        let count: i64 = sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM terminal_layout WHERE title = 'Mobile') \
             + (SELECT count(*) FROM terminal_keybar WHERE title = 'Mobile') \
             + (SELECT count(*) FROM terminal_controls WHERE title = 'Mobile') \
             + (SELECT count(*) FROM terminal_action WHERE display_name = 'Mobile Enter')",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(count, 0);
    }
}
