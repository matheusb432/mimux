//! Terminal action schema: seeded kinds and chords, action payloads, and the command palette.

use super::*;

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
            ("pwf escape".into(), "escape".into(), None),
            ("pwf up".into(), "arrow_up".into(), None),
            ("pwf down".into(), "arrow_down".into(), None),
            ("pwf collapse".into(), "arrow_left".into(), None),
            ("pwf expand".into(), "arrow_right".into(), None),
            ("pwf actions".into(), "o".into(), None),
            ("pwf backlog".into(), "b".into(), None),
            ("pwf status filter".into(), "S".into(), None),
            ("pwf tasks or notes".into(), "tab".into(), None),
            ("pwf projects".into(), "p".into(), None),
            ("pwf refresh".into(), "R".into(), None),
            ("gtl escape".into(), "escape".into(), None),
            ("gtl previous project".into(), "[".into(), None),
            ("gtl next project".into(), "]".into(), None),
            ("gtl sort".into(), "s".into(), None),
            ("gtl push".into(), "p".into(), None),
            ("gtl confirm push".into(), "enter".into(), None),
            ("gtl refresh".into(), "r".into(), None),
            ("gtl projects".into(), "P".into(), None),
            ("gtl overview".into(), "D".into(), None),
            ("Mobile Alt+W".into(), "w".into(), Some("alt".into())),
            ("Mobile Ctrl+J".into(), "j".into(), Some("control".into())),
            ("Mobile Enter".into(), "enter".into(), None),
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
