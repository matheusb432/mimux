#![cfg(test)]

//! Every write to a replicated table stamps its record, whichever connection makes it.

use std::path::Path;

async fn migrated_pool(root: &Path) -> sqlx::SqlitePool {
    let database_path = mimux_infra::db::database_path_in(root);
    mimux_infra::db::build_runtime_pool(&database_path)
        .await
        .unwrap()
}

async fn open_store(pool: &sqlx::SqlitePool) {
    sqlx::query("INSERT INTO local_machine (local_machine_id, name) VALUES (1, 'tower')")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO workspace_store (workspace_store_id, incarnation, sync_rev, clock_hlc) \
         VALUES (1, 7, 0, 0)",
    )
    .execute(pool)
    .await
    .unwrap();
}

async fn run_statement(pool: &sqlx::SqlitePool, statement: &'static str) {
    let result = sqlx::query(statement).execute(pool).await;
    assert!(result.is_ok(), "{statement}: {result:?}");
}

/// The record's place in the change sequence and whether it is a tombstone.
async fn record(pool: &sqlx::SqlitePool, kind: &str, key: &str) -> Option<(i64, bool)> {
    sqlx::query_as("SELECT sync_rev, deleted FROM workspace_record WHERE kind = ?1 AND key = ?2")
        .bind(kind)
        .bind(key)
        .fetch_optional(pool)
        .await
        .unwrap()
}

async fn shared_id(pool: &sqlx::SqlitePool, statement: &'static str) -> String {
    sqlx::query_scalar(statement).fetch_one(pool).await.unwrap()
}

async fn sync_rev(pool: &sqlx::SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT sync_rev FROM workspace_store")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn writes_stay_unrecorded_until_the_store_opens() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    run_statement(
        &pool,
        "INSERT INTO profile (name, position, appearance_color) VALUES ('work', 0, '#102030')",
    )
    .await;
    let records: i64 = sqlx::query_scalar("SELECT count(*) FROM workspace_record")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(records, 0);
    assert_eq!(
        shared_id(&pool, "SELECT shared_id FROM profile WHERE name = 'work'")
            .await
            .len(),
        32,
        "a row takes a shared ID whether or not the store is open"
    );
}

#[tokio::test]
async fn profile_and_project_writes_stamp_their_records_and_deletes_leave_tombstones() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    open_store(&pool).await;

    run_statement(
        &pool,
        "INSERT INTO profile (name, position, appearance_color) VALUES ('work', 0, '#102030')",
    )
    .await;
    let profile = shared_id(&pool, "SELECT shared_id FROM profile WHERE name = 'work'").await;
    assert_eq!(
        record(&pool, "profile", &profile).await.map(|r| r.1),
        Some(false)
    );
    assert!(record(&pool, "profile_projects", &profile).await.is_some());
    let order = record(&pool, "profile_order", "").await.unwrap();

    run_statement(
        &pool,
        "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
         VALUES ('ALP', 'Alpha', '/projects/alpha', 'alpha')",
    )
    .await;
    assert!(record(&pool, "project", "ALP").await.is_some());
    let tabs = record(&pool, "project_tabs", "ALP").await.unwrap();
    let memberships = record(&pool, "profile_projects", &profile).await.unwrap();
    run_statement(
        &pool,
        "INSERT INTO profile_project (profile_id, project_id, position) \
         SELECT profile_id, 'ALP', 0 FROM profile WHERE name = 'work'",
    )
    .await;
    assert!(record(&pool, "profile_projects", &profile).await.unwrap() > memberships);
    run_statement(
        &pool,
        "INSERT INTO project_terminal_tab (project_id, host, session_name, position) \
         VALUES ('ALP', 'tower', 'alpha', 0)",
    )
    .await;
    assert!(record(&pool, "project_tabs", "ALP").await.unwrap() > tabs);
    run_statement(&pool, "UPDATE profile SET position = 3 WHERE name = 'work'").await;
    assert!(record(&pool, "profile_order", "").await.unwrap() > order);

    let version: (i64, String) = sqlx::query_as(
        "SELECT version_hlc, version_machine FROM workspace_record \
         WHERE kind = 'project' AND key = 'ALP'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(version.0 > 0);
    assert_eq!(version.1, "tower");

    run_statement(&pool, "DELETE FROM profile WHERE name = 'work'").await;
    assert_eq!(
        record(&pool, "profile", &profile).await.map(|r| r.1),
        Some(true)
    );
    assert_eq!(
        record(&pool, "profile_projects", &profile)
            .await
            .map(|r| r.1),
        Some(true),
        "a cascaded membership delete leaves the profile's tombstone"
    );
    run_statement(&pool, "DELETE FROM project WHERE project_id = 'ALP'").await;
    assert_eq!(
        record(&pool, "project", "ALP").await.map(|r| r.1),
        Some(true)
    );
    assert_eq!(
        record(&pool, "project_tabs", "ALP").await.map(|r| r.1),
        Some(true)
    );
}

#[tokio::test]
async fn terminal_configuration_writes_stamp_the_aggregate_that_owns_them() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    open_store(&pool).await;

    let mut transaction = pool.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO terminal_action (terminal_action_kind, display_name, icon_id) \
         VALUES ('text', 'Deploy', 'rocket')",
    )
    .execute(&mut *transaction)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO terminal_action_text (terminal_action_id, terminal_text, submit) \
         SELECT terminal_action_id, 'just deploy', 1 FROM terminal_action \
         WHERE display_name = 'Deploy'",
    )
    .execute(&mut *transaction)
    .await
    .unwrap();
    transaction.commit().await.unwrap();
    let action = shared_id(
        &pool,
        "SELECT shared_id FROM terminal_action WHERE display_name = 'Deploy'",
    )
    .await;
    let stamped = record(&pool, "terminal_action", &action).await.unwrap();
    run_statement(&pool, "UPDATE terminal_action_text SET submit = 0").await;
    assert!(record(&pool, "terminal_action", &action).await.unwrap() > stamped);

    run_statement(
        &pool,
        "UPDATE terminal_control SET opacity_behavior = 'opaque' WHERE widget = 'quick_read'",
    )
    .await;
    assert!(
        record(&pool, "terminal_widget_control", "quick_read")
            .await
            .is_some()
    );
    run_statement(
        &pool,
        "UPDATE terminal_action SET icon_id = 'keyboard' WHERE terminal_action_id = \
         (SELECT terminal_action_id FROM terminal_action_built_in WHERE built_in_action = 'escape')",
    )
    .await;
    assert!(
        record(&pool, "terminal_built_in_action", "escape")
            .await
            .is_some()
    );

    let keybar = shared_id(&pool, "SELECT shared_id FROM terminal_keybar LIMIT 1").await;
    run_statement(
        &pool,
        "DELETE FROM terminal_keybar_action WHERE terminal_keybar_id = \
         (SELECT terminal_keybar_id FROM terminal_keybar WHERE shared_id = \
          (SELECT shared_id FROM terminal_keybar LIMIT 1)) AND position = 0",
    )
    .await;
    assert!(record(&pool, "terminal_keybar", &keybar).await.is_some());

    let menu = shared_id(
        &pool,
        "SELECT shared_id FROM cmd_palette_menu WHERE shared_id IS NOT NULL LIMIT 1",
    )
    .await;
    run_statement(
        &pool,
        "UPDATE cmd_palette_menu_entry SET position = position + 100 WHERE cmd_palette_menu_id = \
         (SELECT cmd_palette_menu_id FROM cmd_palette_menu WHERE shared_id = \
          (SELECT shared_id FROM cmd_palette_menu WHERE shared_id IS NOT NULL LIMIT 1))",
    )
    .await;
    assert!(record(&pool, "cmd_palette_menu", &menu).await.is_some());

    let controls = shared_id(&pool, "SELECT shared_id FROM terminal_controls LIMIT 1").await;
    run_statement(&pool, "UPDATE terminal_control_placement SET x = x + 1").await;
    assert!(
        record(&pool, "terminal_controls", &controls)
            .await
            .is_some()
    );

    let layout = shared_id(&pool, "SELECT shared_id FROM terminal_layout LIMIT 1").await;
    run_statement(&pool, "UPDATE terminal_layout SET color = '#123456'").await;
    assert!(record(&pool, "terminal_layout", &layout).await.is_some());

    run_statement(
        &pool,
        "DELETE FROM terminal_action WHERE display_name = 'Deploy'",
    )
    .await;
    assert_eq!(
        record(&pool, "terminal_action", &action).await.map(|r| r.1),
        Some(true),
        "the cascaded payload and control deletes leave the action's tombstone"
    );
}

#[tokio::test]
async fn only_shared_settings_and_device_writes_stamp_their_records() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    open_store(&pool).await;

    let before = sync_rev(&pool).await;
    run_statement(&pool, "UPDATE system_settings SET autostart_enabled = 1").await;
    run_statement(
        &pool,
        "UPDATE system_settings SET terminal_shell_lifecycle = 'tmux'",
    )
    .await;
    run_statement(&pool, "UPDATE profile_state SET active_profile_id = NULL").await;
    assert_eq!(
        sync_rev(&pool).await,
        before,
        "machine-local writes stamp nothing"
    );
    assert!(record(&pool, "system_settings", "").await.is_none());
    run_statement(
        &pool,
        "UPDATE system_settings SET file_icon_theme = 'material'",
    )
    .await;
    assert!(record(&pool, "system_settings", "").await.is_some());

    let device = "ab".repeat(16);
    sqlx::query(
        "INSERT INTO paired_device (device_id, credential_hash, label, origin, created_at) \
         VALUES (?1, randomblob(32), 'Phone', 'https://tower.example', 1)",
    )
    .bind(&device)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        record(&pool, "paired_device", &device).await.map(|r| r.1),
        Some(false)
    );
    run_statement(&pool, "DELETE FROM paired_device").await;
    assert_eq!(
        record(&pool, "paired_device", &device).await.map(|r| r.1),
        Some(true)
    );
}

/// The tables that hold no replicated record: each machine's own state, the replication
/// bookkeeping, and fixed lookups.
const UNREPLICATED_TABLES: [&str; 15] = [
    "agent_store",
    "agent_sync_peer",
    "agent_thread",
    "agent_thread_review",
    "lan_configuration",
    "local_machine",
    "pairing_grant",
    "profile_state",
    "push_subscription",
    "push_vapid_key",
    "terminal_action_kind",
    "workspace_parked",
    "workspace_peer",
    "workspace_record",
    "workspace_store",
];

/// The columns each table whose update trigger names its columns leaves unstamped: row IDs, what
/// a row is created with and never changes, local revision counters, and machine-local settings.
const UNSTAMPED_COLUMNS: [(&str, &[&str]); 4] = [
    ("profile", &["profile_id"]),
    (
        "system_settings",
        &[
            "system_settings_id",
            "terminal_shell_lifecycle",
            "autostart_enabled",
        ],
    ),
    (
        "terminal_control",
        &[
            "terminal_control_id",
            "widget",
            "terminal_action_id",
            "revision",
        ],
    ),
    ("terminal_controls", &["terminal_controls_id", "revision"]),
];

/// Every table either names the triggers that stamp its record or is listed as holding none, so a
/// table added without them fails here rather than replicating silently in part.
#[tokio::test]
async fn every_table_carries_its_stamping_triggers_or_is_listed_as_unreplicated() {
    const EVERY_WRITE: [&str; 3] = ["insert", "update", "delete"];
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    let triggers: Vec<(String, String)> = sqlx::query_as(
        "SELECT tbl_name, name FROM sqlite_master \
         WHERE type = 'trigger' AND name GLOB '*_workspace_*'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let replicated: [(&str, &[&str]); 20] = [
        ("profile", &["insert", "update", "position", "delete"]),
        ("profile_project", &EVERY_WRITE),
        ("project", &EVERY_WRITE),
        ("project_terminal_tab", &EVERY_WRITE),
        ("terminal_action", &EVERY_WRITE),
        ("terminal_action_built_in", &["insert"]),
        ("terminal_action_text", &EVERY_WRITE),
        ("terminal_action_key_combination", &EVERY_WRITE),
        ("terminal_control", &["insert", "update"]),
        ("terminal_keybar", &EVERY_WRITE),
        ("terminal_keybar_action", &EVERY_WRITE),
        ("cmd_palette_menu", &EVERY_WRITE),
        ("cmd_palette_menu_entry", &EVERY_WRITE),
        ("terminal_controls", &EVERY_WRITE),
        ("terminal_control_variant", &EVERY_WRITE),
        ("terminal_control_placement", &EVERY_WRITE),
        ("terminal_layout", &EVERY_WRITE),
        ("terminal_layout_controls", &EVERY_WRITE),
        ("system_settings", &["update"]),
        ("paired_device", &EVERY_WRITE),
    ];
    let mut wanted: Vec<(String, String)> = replicated
        .iter()
        .flat_map(|(table, writes)| {
            writes
                .iter()
                .map(move |write| ((*table).to_owned(), format!("{table}_workspace_{write}")))
        })
        .collect();
    wanted.sort();
    let mut found = triggers;
    found.sort();
    assert_eq!(found, wanted);

    let mut tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' \
         AND name NOT GLOB 'sqlite_*' AND name <> '_sqlx_migrations' ORDER BY name",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    tables.sort();
    let mut classified: Vec<String> = replicated
        .iter()
        .map(|(table, _)| *table)
        .chain(UNREPLICATED_TABLES)
        .map(str::to_owned)
        .collect();
    classified.sort();
    assert_eq!(
        tables, classified,
        "each table replicates or is listed as not"
    );
}

/// A column added to a table whose update trigger names its columns stamps nothing until the
/// trigger names it too, so each column is either named or listed as unstamped.
#[tokio::test]
async fn every_column_of_a_column_filtered_table_is_stamped_or_listed_as_unstamped() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    let filtered: Vec<(String, String)> = sqlx::query_as(
        "SELECT tbl_name, sql FROM sqlite_master \
         WHERE type = 'trigger' AND name GLOB '*_workspace_*' AND sql LIKE '%UPDATE OF%'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let mut stamped: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for (table, sql) in filtered {
        let sql = sql.split_whitespace().collect::<Vec<_>>().join(" ");
        let columns = sql
            .split_once("UPDATE OF")
            .and_then(|(_, rest)| rest.split_once(" ON "))
            .map_or("", |(columns, _)| columns);
        stamped
            .entry(table)
            .or_default()
            .extend(columns.split(',').map(|column| column.trim().to_owned()));
    }
    assert_eq!(
        stamped.keys().map(String::as_str).collect::<Vec<_>>(),
        UNSTAMPED_COLUMNS
            .iter()
            .map(|(table, _)| *table)
            .collect::<Vec<_>>(),
        "each column-filtered table lists its unstamped columns"
    );
    for (table, unstamped) in UNSTAMPED_COLUMNS {
        let mut columns: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info(?1)")
            .bind(table)
            .fetch_all(&pool)
            .await
            .unwrap();
        columns.sort();
        let mut classified: Vec<String> = stamped[table]
            .iter()
            .cloned()
            .chain(unstamped.iter().map(|column| (*column).to_owned()))
            .collect();
        classified.sort();
        assert_eq!(columns, classified, "{table}");
    }
}
