#![cfg(test)]

use std::path::{Path, PathBuf};

async fn migrated_database(root: &Path, profile_names: &[&str], active: Option<&str>) -> PathBuf {
    let database_path = mimux_infra::db::database_path_in(root);
    let migration_pool = mimux_infra::db::build_migration_pool(&database_path)
        .await
        .unwrap();
    mimux_infra::db::migrate_database(&database_path, &migration_pool)
        .await
        .unwrap();
    migration_pool.close().await;
    let pool = mimux_infra::db::build_runtime_pool(&database_path)
        .await
        .unwrap();
    for (position, name) in profile_names.iter().enumerate() {
        sqlx::query("INSERT INTO profile (name, position, appearance_color) VALUES (?1, ?2, ?3)")
            .bind(name)
            .bind(i64::try_from(position).unwrap())
            .bind(format!("#1020{position:02x}"))
            .execute(&pool)
            .await
            .unwrap();
    }
    sqlx::query(
        "UPDATE profile_state SET active_profile_id = \
         (SELECT profile_id FROM profile WHERE name = ?1) WHERE profile_state_id = 1",
    )
    .bind(active)
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;
    database_path
}

async fn active_profile_name(database: &Path) -> Option<String> {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(database))
        .await
        .unwrap();
    let name = sqlx::query_scalar(
        "SELECT profile.name FROM profile_state \
         LEFT JOIN profile ON profile.profile_id = profile_state.active_profile_id \
         WHERE profile_state_id = 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    pool.close().await;
    name
}

async fn exported_snapshot(directory: &Path) -> PathBuf {
    let source =
        migrated_database(&directory.join("source"), &["work", "phone"], Some("phone")).await;
    let snapshot = directory.join("snapshot.db");
    mimux_infra::snapshot::export_database_snapshot(&source, &snapshot)
        .await
        .unwrap();
    snapshot
}

#[tokio::test]
async fn export_omits_the_active_profile() {
    let directory = tempfile::tempdir().unwrap();

    let snapshot = exported_snapshot(directory.path()).await;

    assert_eq!(active_profile_name(&snapshot).await, None);
}

#[tokio::test]
async fn import_keeps_the_receivers_active_profile_when_the_snapshot_has_it() {
    let directory = tempfile::tempdir().unwrap();
    let snapshot = exported_snapshot(directory.path()).await;
    let receiver = migrated_database(
        &directory.path().join("receiver"),
        &["work", "phone"],
        Some("work"),
    )
    .await;
    let staged = directory.path().join("staged.db");

    mimux_infra::snapshot::stage_database_snapshot(&snapshot, &staged, &receiver)
        .await
        .unwrap();

    assert_eq!(active_profile_name(&staged).await.as_deref(), Some("work"));
}

#[tokio::test]
async fn a_snapshot_from_before_the_git_module_gains_the_git_catalog_on_import() {
    let directory = tempfile::tempdir().unwrap();
    let snapshot = exported_snapshot(directory.path()).await;
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&snapshot)
                .foreign_keys(false),
        )
        .await
        .unwrap();
    let git_objects: Vec<(String, String)> = sqlx::query_as(
        "SELECT type, name FROM sqlite_schema \
         WHERE (name LIKE 'git\\_%' ESCAPE '\\' OR name = '_sqlx_migrations_git') \
         AND type IN ('table', 'view') ORDER BY type = 'table'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    for (kind, name) in git_objects {
        sqlx::query(sqlx::AssertSqlSafe(format!("DROP {kind} {name}")))
            .execute(&pool)
            .await
            .unwrap();
    }
    pool.close().await;
    let receiver =
        migrated_database(&directory.path().join("receiver"), &["work"], Some("work")).await;
    let staged = directory.path().join("staged.db");

    let staged_snapshot =
        mimux_infra::snapshot::stage_database_snapshot(&snapshot, &staged, &receiver)
            .await
            .unwrap();

    assert_eq!(
        staged_snapshot.snapshot_schema_version,
        staged_snapshot.schema_version
    );
    let git_migrations = std::fs::read_dir(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../mimux-migrator/migrations_git"
    ))
    .unwrap()
    .filter(|entry| {
        entry.as_ref().is_ok_and(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "sql")
        })
    })
    .count();
    assert_eq!(
        count_on(&staged, "SELECT count(*) FROM _sqlx_migrations_git").await,
        i64::try_from(git_migrations).unwrap()
    );
}

#[tokio::test]
async fn import_clears_an_active_profile_the_snapshot_lacks() {
    let directory = tempfile::tempdir().unwrap();
    let snapshot = exported_snapshot(directory.path()).await;
    let receiver = migrated_database(
        &directory.path().join("receiver"),
        &["work", "phone", "laptop"],
        Some("laptop"),
    )
    .await;
    let staged = directory.path().join("staged.db");

    mimux_infra::snapshot::stage_database_snapshot(&snapshot, &staged, &receiver)
        .await
        .unwrap();

    assert_eq!(active_profile_name(&staged).await, None);
}

#[tokio::test]
async fn import_gives_the_snapshots_profiles_this_machines_ids_by_name() {
    let directory = tempfile::tempdir().unwrap();
    let source =
        migrated_database(&directory.path().join("source"), &["work", "phone"], None).await;
    seed_profile_project(&source, "phone").await;
    let snapshot = directory.path().join("snapshot.db");
    mimux_infra::snapshot::export_database_snapshot(&source, &snapshot)
        .await
        .unwrap();
    let receiver = migrated_database(
        &directory.path().join("receiver"),
        &["phone", "laptop"],
        Some("phone"),
    )
    .await;
    let receiver_ids = profile_ids(&receiver).await;
    let receiver_phone_id = receiver_ids
        .iter()
        .find(|(name, _)| name == "phone")
        .unwrap()
        .1;
    let staged = directory.path().join("staged.db");

    mimux_infra::snapshot::stage_database_snapshot(&snapshot, &staged, &receiver)
        .await
        .unwrap();

    let staged_ids = profile_ids(&staged).await;
    assert_eq!(staged_ids[0], ("phone".to_owned(), receiver_phone_id));
    assert_eq!(staged_ids[1].0, "work");
    assert!(
        !receiver_ids.iter().any(|(_, id)| *id == staged_ids[1].1),
        "a profile the receiver lacks takes an id none of its profiles holds"
    );
    assert_eq!(active_profile_name(&staged).await.as_deref(), Some("phone"));
    assert_eq!(
        profile_projects(&staged).await,
        [(receiver_phone_id, "ALP".to_owned())]
    );
}

#[tokio::test]
async fn import_gives_a_renamed_profile_its_id_over_another_that_took_its_name() {
    let directory = tempfile::tempdir().unwrap();
    let source = migrated_database(&directory.path().join("source"), &["work"], None).await;
    let snapshot = directory.path().join("snapshot.db");
    mimux_infra::snapshot::export_database_snapshot(&source, &snapshot)
        .await
        .unwrap();
    let receiver_home = directory.path().join("receiver");
    let receiver = migrated_database(&receiver_home, &["other"], None).await;
    let pool = mimux_infra::db::build_runtime_pool(&receiver)
        .await
        .unwrap();
    sqlx::raw_sql(
        "UPDATE profile SET name = 'work', appearance_icon = 'heart'; \
         INSERT INTO profile (name, position, appearance_icon) VALUES ('job', 1, 'terminal');",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE profile SET shared_id = ?1 WHERE name = 'job'")
        .bind(profile_shared_id(&source, "work").await)
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    let renamed_id = profile_ids(&receiver).await[0].1;
    let staged = directory.path().join("staged.db");

    mimux_infra::snapshot::stage_database_snapshot(&snapshot, &staged, &receiver)
        .await
        .unwrap();

    assert_eq!(
        profile_ids(&staged).await,
        [("work".to_owned(), renamed_id)]
    );
}

async fn profile_shared_id(database: &Path, profile_name: &str) -> String {
    let pool = mimux_infra::db::build_runtime_pool(database).await.unwrap();
    let shared_id = sqlx::query_scalar("SELECT shared_id FROM profile WHERE name = ?1")
        .bind(profile_name)
        .fetch_one(&pool)
        .await
        .unwrap();
    pool.close().await;
    shared_id
}

async fn seed_profile_project(database: &Path, profile_name: &str) {
    let pool = mimux_infra::db::build_runtime_pool(database).await.unwrap();
    sqlx::query(
        "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
         VALUES ('ALP', 'Alpha', '/projects/alpha', 'alpha')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_id, position) \
         SELECT profile_id, 'ALP', 0 FROM profile WHERE name = ?1",
    )
    .bind(profile_name)
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;
}

async fn profile_ids(database: &Path) -> Vec<(String, i64)> {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(database))
        .await
        .unwrap();
    let ids = sqlx::query_as("SELECT name, profile_id FROM profile ORDER BY name")
        .fetch_all(&pool)
        .await
        .unwrap();
    pool.close().await;
    ids
}

async fn profile_projects(database: &Path) -> Vec<(i64, String)> {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(database))
        .await
        .unwrap();
    let memberships =
        sqlx::query_as("SELECT profile_id, project_id FROM profile_project ORDER BY profile_id")
            .fetch_all(&pool)
            .await
            .unwrap();
    pool.close().await;
    memberships
}

async fn seed_project_tabs(database: &Path, tabs: &[(Option<&str>, &str)]) {
    let pool = mimux_infra::db::build_runtime_pool(database).await.unwrap();
    sqlx::query(
        "INSERT OR IGNORE INTO project (project_id, display_name, directory, mux_session_name) \
         VALUES ('ALP', 'Alpha', '/projects/alpha', 'alpha')",
    )
    .execute(&pool)
    .await
    .unwrap();
    for (position, (host, session)) in tabs.iter().enumerate() {
        sqlx::query(
            "INSERT INTO project_terminal_tab (project_id, host, session_name, position) \
             VALUES ('ALP', ?1, ?2, ?3)",
        )
        .bind(host)
        .bind(session)
        .bind(i64::try_from(position).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    }
    pool.close().await;
}

async fn saved_tabs(database: &Path) -> Vec<(Option<String>, String)> {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(database))
        .await
        .unwrap();
    let tabs = sqlx::query_as(
        "SELECT host, session_name FROM project_terminal_tab ORDER BY project_id, position",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    pool.close().await;
    tabs
}

async fn record_local_machine(database: &Path, name: &str) {
    let pool = mimux_infra::db::build_runtime_pool(database).await.unwrap();
    sqlx::query("INSERT INTO local_machine (local_machine_id, name) VALUES (1, ?1)")
        .bind(name)
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
}

async fn local_machine_names(database: &Path) -> Vec<String> {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(database))
        .await
        .unwrap();
    let names = sqlx::query_scalar("SELECT name FROM local_machine")
        .fetch_all(&pool)
        .await
        .unwrap();
    pool.close().await;
    names
}

#[tokio::test]
async fn handoff_carries_this_machines_tabs_and_keeps_each_machines_remote_tabs() {
    let directory = tempfile::tempdir().unwrap();
    let source = migrated_database(&directory.path().join("source"), &["work"], None).await;
    record_local_machine(&source, "tower").await;
    seed_project_tabs(
        &source,
        &[(Some("tower"), "alpha"), (Some("desk"), "alpha-1")],
    )
    .await;
    let snapshot = directory.path().join("snapshot.db");
    mimux_infra::snapshot::export_database_snapshot(&source, &snapshot)
        .await
        .unwrap();
    assert_eq!(saved_tabs(&snapshot).await, [(None, "alpha".to_owned())]);
    assert_eq!(local_machine_names(&snapshot).await, Vec::<String>::new());

    let receiver = migrated_database(&directory.path().join("receiver"), &["work"], None).await;
    record_local_machine(&receiver, "gus").await;
    seed_project_tabs(
        &receiver,
        &[
            (Some("notebook"), "alpha-2"),
            (Some("gus"), "alpha-3"),
            (Some("notebook"), "alpha-4"),
        ],
    )
    .await;
    let staged = directory.path().join("staged.db");
    mimux_infra::snapshot::stage_database_snapshot(&snapshot, &staged, &receiver)
        .await
        .unwrap();

    assert_eq!(
        saved_tabs(&staged).await,
        [
            (None, "alpha".to_owned()),
            (Some("notebook".to_owned()), "alpha-2".to_owned()),
            (Some("notebook".to_owned()), "alpha-4".to_owned())
        ]
    );
    assert_eq!(local_machine_names(&staged).await, Vec::<String>::new());
}

async fn execute_on(database: &Path, statement: &'static str) {
    let pool = mimux_infra::db::build_runtime_pool(database).await.unwrap();
    sqlx::query(statement).execute(&pool).await.unwrap();
    pool.close().await;
}

async fn count_on(database: &Path, statement: &'static str) -> i64 {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(database))
        .await
        .unwrap();
    let count = sqlx::query_scalar(statement)
        .fetch_one(&pool)
        .await
        .unwrap();
    pool.close().await;
    count
}

/// Each machine keeps its LAN access and its workspace store, whose records and peers name this
/// machine's replication; an import marks the target's store to restamp, so the snapshot's
/// workspace reaches its peers.
#[tokio::test]
async fn handoff_keeps_each_machines_lan_access_and_workspace_store() {
    let directory = tempfile::tempdir().unwrap();
    let source = migrated_database(&directory.path().join("source"), &["work"], None).await;
    record_local_machine(&source, "tower").await;
    execute_on(
        &source,
        "INSERT INTO replica_store (replica_store_id, incarnation, sync_rev, clock_hlc) \
         VALUES (1, 7, 0, 0)",
    )
    .await;
    execute_on(
        &source,
        "UPDATE system_settings SET file_icon_theme = 'material'",
    )
    .await;
    execute_on(
        &source,
        "INSERT INTO replica_peer (peer_machine, sync_rev, joined_at) VALUES ('gus', 0, 1)",
    )
    .await;
    execute_on(
        &source,
        "INSERT INTO lan_configuration (singleton, enabled, port) VALUES (1, 1, 7682)",
    )
    .await;
    let snapshot = directory.path().join("snapshot.db");
    mimux_infra::snapshot::export_database_snapshot(&source, &snapshot)
        .await
        .unwrap();
    for statement in [
        "SELECT count(*) FROM replica_store",
        "SELECT count(*) FROM replica_record",
        "SELECT count(*) FROM replica_peer",
        "SELECT count(*) FROM lan_configuration",
    ] {
        assert_eq!(count_on(&snapshot, statement).await, 0, "{statement}");
    }

    let receiver = migrated_database(&directory.path().join("receiver"), &["work"], None).await;
    record_local_machine(&receiver, "gus").await;
    execute_on(
        &receiver,
        "INSERT INTO replica_store (replica_store_id, incarnation, sync_rev, clock_hlc) \
         VALUES (1, 9, 0, 0)",
    )
    .await;
    execute_on(
        &receiver,
        "UPDATE system_settings SET file_icon_theme = 'material'",
    )
    .await;
    execute_on(
        &receiver,
        "INSERT INTO replica_peer (peer_machine, sync_rev, joined_at) VALUES ('tower', 0, 1)",
    )
    .await;
    execute_on(
        &receiver,
        "INSERT INTO lan_configuration (singleton, enabled, port) VALUES (1, 0, 7690)",
    )
    .await;
    let staged = directory.path().join("staged.db");
    mimux_infra::snapshot::stage_database_snapshot(&snapshot, &staged, &receiver)
        .await
        .unwrap();

    assert_eq!(
        count_on(
            &staged,
            "SELECT count(*) FROM replica_store WHERE incarnation = 9 AND restamp = 1"
        )
        .await,
        1
    );
    assert_eq!(
        count_on(
            &staged,
            "SELECT count(*) FROM replica_record WHERE kind = 'core.system_settings'"
        )
        .await,
        1
    );
    assert_eq!(
        count_on(
            &staged,
            "SELECT count(*) FROM replica_peer WHERE peer_machine = 'tower'"
        )
        .await,
        1
    );
    assert_eq!(
        count_on(
            &staged,
            "SELECT count(*) FROM lan_configuration WHERE enabled = 0 AND port = 7690"
        )
        .await,
        1
    );
}

/// Each machine keeps the events its browsers reported: a snapshot leaves them out, and an import
/// keeps the target's.
#[tokio::test]
async fn handoff_keeps_each_machines_client_events() {
    let directory = tempfile::tempdir().unwrap();
    let source = migrated_database(&directory.path().join("source"), &["work"], None).await;
    insert_client_event(&source, 1).await;
    let snapshot = directory.path().join("snapshot.db");
    mimux_infra::snapshot::export_database_snapshot(&source, &snapshot)
        .await
        .unwrap();
    assert_eq!(
        count_on(&snapshot, "SELECT count(*) FROM client_event").await,
        0
    );

    let receiver = migrated_database(&directory.path().join("receiver"), &["work"], None).await;
    insert_client_event(&receiver, 2).await;
    let staged = directory.path().join("staged.db");
    mimux_infra::snapshot::stage_database_snapshot(&snapshot, &staged, &receiver)
        .await
        .unwrap();

    assert_eq!(
        count_on(&staged, "SELECT sum(event_key) FROM client_event").await,
        2,
        "the target's event alone stays"
    );
}

/// Each machine keeps its paired devices' passcodes and the codes that pair devices with one: a
/// snapshot leaves them out, and an import keeps the target's.
#[tokio::test]
async fn handoff_keeps_each_machines_device_passcodes() {
    let directory = tempfile::tempdir().unwrap();
    let source = migrated_database(&directory.path().join("source"), &["work"], None).await;
    insert_passcode_device(&source, "aa").await;
    let snapshot = directory.path().join("snapshot.db");
    mimux_infra::snapshot::export_database_snapshot(&source, &snapshot)
        .await
        .unwrap();
    for statement in [
        "SELECT count(*) FROM paired_device_passcode",
        "SELECT count(*) FROM pairing_grant",
    ] {
        assert_eq!(count_on(&snapshot, statement).await, 0, "{statement}");
    }

    let receiver = migrated_database(&directory.path().join("receiver"), &["work"], None).await;
    insert_passcode_device(&receiver, "bb").await;
    let staged = directory.path().join("staged.db");
    mimux_infra::snapshot::stage_database_snapshot(&snapshot, &staged, &receiver)
        .await
        .unwrap();

    assert_eq!(
        count_on(
            &staged,
            "SELECT count(*) FROM paired_device_passcode \
             WHERE device_id = 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb' AND length(unlock_key) = 32"
        )
        .await,
        1,
        "the target's passcode alone stays"
    );
    assert_eq!(
        count_on(
            &staged,
            "SELECT count(*) FROM pairing_grant WHERE length(passcode_hash) = 32"
        )
        .await,
        1
    );
}

/// A device paired on `database` with a passcode, and a code that pairs another with one, whose
/// secrets are each [`passcode_secret`] of `byte`.
async fn insert_passcode_device(database: &Path, byte: &str) {
    let pool = mimux_infra::db::build_runtime_pool(database).await.unwrap();
    let device = byte.repeat(16);
    let secret = passcode_secret(byte).to_vec();
    sqlx::query(
        "INSERT INTO paired_device (device_id, credential_hash, label, origin, created_at) \
         VALUES (?1, randomblob(32), 'Phone', 'https://tower.example', 1)",
    )
    .bind(&device)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO paired_device_passcode \
             (device_id, passcode_salt, passcode_hash, unlock_key, changed_at) \
         VALUES (?1, randomblob(16), ?2, ?2, 1)",
    )
    .bind(&device)
    .bind(&secret)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO pairing_grant \
             (credential_hash, origin, expires_at, passcode_salt, passcode_hash, unlock_key) \
         VALUES (randomblob(32), 'https://tower.example', 1, randomblob(16), ?1, ?1)",
    )
    .bind(&secret)
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;
}

/// The passcode hash and unlock key [`insert_passcode_device`] stores for `byte`, which no
/// other value in a database repeats.
fn passcode_secret(byte: &str) -> [u8; 32] {
    [u8::from_str_radix(byte, 16).unwrap(); 32]
}

/// A snapshot leaves no byte of the removed passcodes in its file, whose free pages would
/// otherwise keep the rows its export deleted.
#[tokio::test]
async fn a_snapshot_file_keeps_no_trace_of_the_device_passcodes() {
    let directory = tempfile::tempdir().unwrap();
    let source = migrated_database(&directory.path().join("source"), &["work"], None).await;
    insert_passcode_device(&source, "aa").await;
    let snapshot = directory.path().join("snapshot.db");

    mimux_infra::snapshot::export_database_snapshot(&source, &snapshot)
        .await
        .unwrap();

    let secret = passcode_secret("aa");
    let bytes = std::fs::read(&snapshot).unwrap();
    assert!(
        !bytes.windows(secret.len()).any(|window| window == secret),
        "the snapshot file holds a passcode hash"
    );
}

async fn insert_client_event(database: &Path, key: i64) {
    let pool = mimux_infra::db::build_runtime_pool(database).await.unwrap();
    sqlx::query(
        "INSERT INTO client_event \
         (event_key, occurred_at_unix_ms, received_at_unix_ms, page_visible, kind, detail) \
         VALUES (?1, 1, 1, 1, 'page_hidden', '{}')",
    )
    .bind(key)
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;
}

async fn shared_ids(database: &Path) -> Vec<(String, String, String)> {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(database))
        .await
        .unwrap();
    let ids = sqlx::query_as(
        "SELECT 'layout', title, shared_id FROM terminal_layout \
         UNION ALL SELECT 'keybar', title, shared_id FROM terminal_keybar \
         UNION ALL SELECT 'controls', title, shared_id FROM terminal_controls \
         UNION ALL SELECT 'menu', display_name, shared_id FROM cmd_palette_menu \
             WHERE shared_id IS NOT NULL \
         UNION ALL SELECT 'action', ifnull(display_name, terminal_action_id), shared_id \
             FROM terminal_action WHERE shared_id IS NOT NULL \
         UNION ALL SELECT 'profile', name, shared_id FROM profile \
         ORDER BY 1, 2",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    pool.close().await;
    ids
}

/// A snapshot whose records took other shared IDs, as one from before shared IDs or from another
/// machine does, keeps the replaced records' IDs for the ones that match, so an import updates
/// them on joined machines instead of deleting and recreating them.
#[tokio::test]
async fn an_imported_record_keeps_the_shared_id_of_the_record_it_replaces() {
    use mimux_application::workspace::{
        keep_workspace_shared_ids::{self, KeepWorkspaceSharedIds},
        list_shared_workspace_records::{self, ListSharedWorkspaceRecords},
    };

    let directory = tempfile::tempdir().unwrap();
    let replaced = migrated_database(&directory.path().join("replaced"), &["work"], None).await;
    let imported =
        migrated_database(&directory.path().join("imported"), &["work", "phone"], None).await;
    let (replaced_ids, imported_ids) = (shared_ids(&replaced).await, shared_ids(&imported).await);
    assert_ne!(
        replaced_ids[0].2, imported_ids[0].2,
        "each database minted its own IDs"
    );

    let replaced_pool = mimux_infra::snapshot::open_replaced_database(&replaced)
        .await
        .unwrap()
        .unwrap();
    let records = list_shared_workspace_records::execute(
        ListSharedWorkspaceRecords,
        &mut replaced_pool.acquire().await.unwrap(),
    )
    .await
    .unwrap();
    replaced_pool.close().await;
    let imported_pool = mimux_infra::snapshot::open_staged_database(&imported)
        .await
        .unwrap();
    let kept = keep_workspace_shared_ids::execute(
        KeepWorkspaceSharedIds { replaced: records },
        &mut imported_pool.acquire().await.unwrap(),
    )
    .await
    .unwrap();
    imported_pool.close().await;

    let renamed = shared_ids(&imported).await;
    let phone = renamed
        .iter()
        .find(|(kind, name, _)| kind == "profile" && name == "phone")
        .unwrap()
        .clone();
    let only_imported = imported_ids
        .iter()
        .find(|(kind, name, _)| kind == "profile" && name == "phone")
        .unwrap();
    assert_eq!(
        &phone, only_imported,
        "a record only the snapshot holds keeps its ID"
    );
    let matched: Vec<_> = renamed
        .into_iter()
        .filter(|record| *record != phone)
        .collect();
    assert_eq!(matched, replaced_ids);
    let minted_apart = replaced_ids
        .iter()
        .filter(|record| !imported_ids.contains(record))
        .count();
    assert_eq!(
        kept.renamed, minted_apart,
        "records seeded under the same ID on every box keep it"
    );
}
