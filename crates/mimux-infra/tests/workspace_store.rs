#![cfg(test)]

//! Opening the workspace store versions what the triggers could not.

use mimux_application::workspace::open_workspace_store::{self, OpenWorkspaceStore};
use mimux_models::workspace::WorkspaceStoreIncarnation;

async fn named_pool(root: &std::path::Path) -> sqlx::SqlitePool {
    let pool = mimux_infra::db::build_runtime_pool(&mimux_infra::db::database_path_in(root))
        .await
        .unwrap();
    sqlx::query("INSERT INTO local_machine (local_machine_id, name) VALUES (1, 'tower')")
        .execute(&pool)
        .await
        .unwrap();
    pool
}

async fn open(pool: &sqlx::SqlitePool) -> open_workspace_store::OpenedWorkspaceStore {
    let mut connection = pool.acquire().await.unwrap();
    open_workspace_store::execute(
        OpenWorkspaceStore {
            fresh_incarnation: WorkspaceStoreIncarnation::new(u64::MAX),
        },
        &mut connection,
    )
    .await
    .unwrap()
}

async fn live_record_count(pool: &sqlx::SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM workspace_record WHERE deleted = 0")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn opening_a_new_store_versions_every_live_record_once() {
    let directory = tempfile::tempdir().unwrap();
    let pool = named_pool(directory.path()).await;
    sqlx::query(
        "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
         VALUES ('ALP', 'Alpha', '/projects/alpha', 'alpha')",
    )
    .execute(&pool)
    .await
    .unwrap();

    let opened = open(&pool).await;

    assert_eq!(opened.identity.machine.as_ref(), "tower");
    assert_eq!(
        opened.identity.incarnation,
        WorkspaceStoreIncarnation::new(u64::MAX)
    );
    assert!(opened.records_stamped > 0);
    assert_eq!(live_record_count(&pool).await, opened.records_stamped);
    assert_eq!(
        u64::try_from(opened.records_stamped).unwrap(),
        opened.identity.sync_rev.get()
    );
    for (kind, key) in [
        ("project", "ALP"),
        ("project_tabs", "ALP"),
        ("system_settings", ""),
    ] {
        let held: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM workspace_record WHERE kind = ?1 AND key = ?2)",
        )
        .bind(kind)
        .bind(key)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(held, "{kind} {key}");
    }

    let reopened = open(&pool).await;
    assert_eq!(
        (reopened.records_stamped, reopened.records_tombstoned),
        (0, 0)
    );
    assert_eq!(reopened.identity, opened.identity);
}

#[tokio::test]
async fn opening_tombstones_gone_aggregates_and_restamps_an_imported_workspace() {
    let directory = tempfile::tempdir().unwrap();
    let pool = named_pool(directory.path()).await;
    let opened = open(&pool).await;
    sqlx::query(
        "INSERT INTO workspace_record (kind, key, version_hlc, version_machine, sync_rev, deleted) \
         SELECT 'project', 'GON', 1, 'gus', sync_rev + 1, 0 FROM workspace_store",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE workspace_store SET restamp = 1, sync_rev = sync_rev + 1")
        .execute(&pool)
        .await
        .unwrap();

    let reopened = open(&pool).await;

    assert_eq!(reopened.records_tombstoned, 1);
    assert_eq!(reopened.records_stamped, opened.records_stamped);
    let gone: (bool, String) = sqlx::query_as(
        "SELECT deleted, version_machine FROM workspace_record \
         WHERE kind = 'project' AND key = 'GON'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(gone, (true, "tower".to_owned()));
    let restamp: bool = sqlx::query_scalar("SELECT restamp FROM workspace_store")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!restamp);
    assert_eq!(
        reopened.identity.sync_rev.get(),
        opened.identity.sync_rev.get()
            + 1
            + u64::try_from(reopened.records_stamped + reopened.records_tombstoned).unwrap()
    );
}

/// A revocation still on its way from a peer must stand against a device the import target kept.
#[tokio::test]
async fn an_imports_restamp_leaves_each_paired_devices_version_as_it_was() {
    let directory = tempfile::tempdir().unwrap();
    let pool = named_pool(directory.path()).await;
    sqlx::query(
        "INSERT INTO paired_device (device_id, credential_hash, label, origin, created_at) \
         VALUES (?1, ?2, 'Phone', 'https://box.example', 1)",
    )
    .bind("ab".repeat(16))
    .bind(vec![7_u8; 32])
    .execute(&pool)
    .await
    .unwrap();
    open(&pool).await;
    let versions = || async {
        sqlx::query_as::<_, (String, i64)>(
            "SELECT kind, version_hlc FROM workspace_record \
             WHERE kind IN ('paired_device', 'system_settings') ORDER BY kind",
        )
        .fetch_all(&pool)
        .await
        .unwrap()
    };
    let before = versions().await;
    sqlx::query("UPDATE workspace_store SET restamp = 1, clock_hlc = clock_hlc + 1000")
        .execute(&pool)
        .await
        .unwrap();

    open(&pool).await;

    let after = versions().await;
    assert_eq!(after[0], before[0], "the device keeps its version");
    assert!(after[1].1 > before[1].1, "the settings take a fresh one");
}
