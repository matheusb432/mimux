#![cfg(test)]

//! A database replicating before the replica module takes it over keeps its records' versions,
//! names its kinds by core's module, and pulls its peers again from the start.

const MIGRATIONS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../mimux-migrator/migrations");
/// The last migration before the replica module.
const WORKSPACE_REPLICATION_LAST: i64 = 19;

/// A database migrated through the workspace replication the replica module replaces, holding a
/// stamped project, a joined peer's cursor, and a parked record.
async fn workspace_database(path: &std::path::Path) -> sqlx::SqlitePool {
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
    let mut migrator = sqlx::migrate::Migrator::new(std::path::Path::new(MIGRATIONS))
        .await
        .unwrap();
    migrator.migrations = migrator
        .migrations
        .iter()
        .filter(|migration| migration.version <= WORKSPACE_REPLICATION_LAST)
        .cloned()
        .collect::<Vec<_>>()
        .into();
    migrator.run(&pool).await.unwrap();
    for statement in [
        "INSERT INTO local_machine (local_machine_id, name) VALUES (1, 'tower')",
        "INSERT INTO workspace_store (workspace_store_id, incarnation, sync_rev, clock_hlc) \
         VALUES (1, 7, 0, 0)",
        "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
         VALUES ('ALP', 'Alpha', '/projects/alpha', 'alpha')",
        "INSERT INTO workspace_peer (peer_machine, incarnation, sync_rev, joined_at) \
         VALUES ('gus', 3, 40, 1)",
        "INSERT INTO workspace_parked \
         (kind, key, version_hlc, version_machine, record, reason, parked_at) \
         VALUES ('profile', 'ab', 1, 'gus', x'00', 'waits', 1)",
    ] {
        sqlx::query(statement).execute(&pool).await.unwrap();
    }
    pool
}

#[tokio::test]
async fn upgrading_keeps_record_versions_under_cores_kinds_and_rewinds_peers() {
    let directory = tempfile::tempdir().unwrap();
    let path = mimux_infra::db::database_path_in(directory.path());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let old = workspace_database(&path).await;
    let before: (i64, String, i64) = sqlx::query_as(
        "SELECT version_hlc, version_machine, sync_rev FROM workspace_record \
         WHERE kind = 'project' AND key = 'ALP'",
    )
    .fetch_one(&old)
    .await
    .unwrap();
    old.close().await;

    let pool = mimux_infra::db::build_runtime_pool(&path).await.unwrap();

    let after: (i64, String, i64) = sqlx::query_as(
        "SELECT version_hlc, version_machine, sync_rev FROM replica_record \
         WHERE kind = 'core.project' AND key = 'ALP'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(after, before, "a record keeps its version and place");
    let unprefixed: i64 =
        sqlx::query_scalar("SELECT count(*) FROM replica_record WHERE kind NOT GLOB 'core.*'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(unprefixed, 0);
    let peer: (Option<i64>, i64) =
        sqlx::query_as("SELECT incarnation, sync_rev FROM replica_peer WHERE peer_machine = 'gus'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        peer,
        (Some(3), 0),
        "the peer is pulled again from the start"
    );
    let parked: i64 = sqlx::query_scalar("SELECT count(*) FROM replica_parked")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(parked, 0);
    let leftover: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sqlite_master WHERE name GLOB 'workspace_*' OR name GLOB '*_workspace_*'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        leftover, 0,
        "nothing of the workspace tables or triggers remains"
    );

    sqlx::query("UPDATE project SET display_name = 'Alpha 2' WHERE project_id = 'ALP'")
        .execute(&pool)
        .await
        .unwrap();
    let stamped: i64 = sqlx::query_scalar(
        "SELECT sync_rev FROM replica_record WHERE kind = 'core.project' AND key = 'ALP'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        stamped > before.2,
        "core's triggers stamp through the replica store"
    );
}
