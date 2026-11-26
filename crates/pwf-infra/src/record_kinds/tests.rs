#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

use mimux_replica_models::{MachineName, ReplicaHlc};
use sqlx::{SqliteConnection, SqlitePool};

use super::*;

const HOME: &str = "/home/u";

fn kinds() -> TasksRecordKinds {
    TasksRecordKinds::new(HomeDirectory::new(HOME.into())).unwrap()
}

fn name(kind: TasksRecordKind, key: &str) -> RecordName {
    RecordName::try_from_parts(kind.as_str().to_owned(), key.to_owned()).unwrap()
}

fn version(hlc: i64) -> ReplicaVersion {
    ReplicaVersion {
        hlc: ReplicaHlc::new(hlc),
        machine: MachineName::try_new("gus".to_owned()).unwrap(),
    }
}

fn value(json: &str) -> EncodedRecordValue {
    EncodedRecordValue::new(json.as_bytes().to_vec())
}

/// A connection to a database with every catalog, this box named and a page applying.
async fn applying(pool: &SqlitePool) -> sqlx::pool::PoolConnection<sqlx::Sqlite> {
    let mut connection = pool.acquire().await.unwrap();
    sqlx::query("INSERT INTO local_machine (name) VALUES ('tower')")
        .execute(&mut *connection)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO replica_store (replica_store_id, incarnation, sync_rev, clock_hlc, applying) \
         VALUES (1, 7, 0, 0, 1)",
    )
    .execute(&mut *connection)
    .await
    .unwrap();
    connection
}

async fn apply(
    connection: &mut SqliteConnection,
    record: &RecordName,
    held: Option<&str>,
    at: i64,
) -> Result<TasksApplied, ReplicaApplyRefusal> {
    RecordKindWrites::apply(
        &kinds(),
        record,
        held.map(value).as_ref(),
        Some(&version(at)),
        connection,
    )
    .await
    .unwrap()
}

const PROJECT: &str =
    r#"{"tasks_kind":"directory","tasks_path":"~/tasks/foo","obsidian_vault":"~/notes"}"#;
/// A box on an older release also sends the project's title, source, and creation time.
const PROJECT_OLDER: &str = r#"{"title":"foo","source":{"kind":"directory","value":"~/projects/foo"},
    "tasks_kind":"directory","tasks_path":"~/tasks/foo","obsidian_vault":null,
    "created_at":"2026-07-26T00:00:00.000Z"}"#;

/// Records stamped by this box, as kind and key.
async fn local_stamps(connection: &mut SqliteConnection) -> Vec<(String, String, bool)> {
    sqlx::query_as(
        "SELECT kind, key, deleted FROM replica_record WHERE version_machine = 'tower' \
         ORDER BY kind, key",
    )
    .fetch_all(connection)
    .await
    .unwrap()
}

#[tokio::test]
async fn a_project_applies_and_reads_back_its_home_relative_paths() {
    let (pool, _directory) = crate::database::migrated_test_database().await.unwrap();
    let mut connection = applying(&pool).await;
    let project = name(TasksRecordKind::Project, "FOO");

    apply(&mut connection, &project, Some(PROJECT), 5)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE tasks_project_settings \
         SET tasks_path = '/home/u/tasks/foo', obsidian_vault = '/home/u/notes'",
    )
    .execute(&mut *connection)
    .await
    .unwrap();

    let read = RecordKindReads::read(&kinds(), &project, &mut *connection)
        .await
        .unwrap()
        .unwrap();
    let read: ProjectSettingsRecordValue = decode_record_value(read.as_bytes()).unwrap();
    assert_eq!(read.tasks_path, "~/tasks/foo");
    assert_eq!(read.obsidian_vault.as_deref(), Some("~/notes"));
    assert_eq!(local_stamps(&mut connection).await, Vec::new());
}

#[tokio::test]
async fn an_older_boxs_project_value_applies_its_settings() {
    let (pool, _directory) = crate::database::migrated_test_database().await.unwrap();
    let mut connection = applying(&pool).await;
    apply(
        &mut connection,
        &name(TasksRecordKind::Project, "FOO"),
        Some(PROJECT_OLDER),
        5,
    )
    .await
    .unwrap();
    let held: (String, Option<String>) =
        sqlx::query_as("SELECT tasks_path, obsidian_vault FROM tasks_project_settings")
            .fetch_one(&mut *connection)
            .await
            .unwrap();
    assert_eq!(held, ("~/tasks/foo".to_owned(), None));
}

#[tokio::test]
async fn a_peers_project_that_clashes_with_another_here_parks() {
    let (pool, _directory) = crate::database::migrated_test_database().await.unwrap();
    let mut connection = applying(&pool).await;
    apply(
        &mut connection,
        &name(TasksRecordKind::Project, "FOO"),
        Some(PROJECT),
        5,
    )
    .await
    .unwrap();

    let clash = apply(
        &mut connection,
        &name(TasksRecordKind::Project, "BAR"),
        Some(PROJECT),
        6,
    )
    .await;
    assert!(
        matches!(clash, Err(ReplicaApplyRefusal::Clash(_))),
        "{clash:?}"
    );
}

#[tokio::test]
async fn records_of_a_missing_project_or_group_wait_for_it() {
    let (pool, _directory) = crate::database::migrated_test_database().await.unwrap();
    let mut connection = applying(&pool).await;
    let child = name(TasksRecordKind::TaskGroup, "FOO/docs");

    let missing = apply(&mut connection, &child, Some(r#"{"parent":null}"#), 5).await;
    assert!(matches!(
        missing,
        Err(ReplicaApplyRefusal::MissingReference(_))
    ));
    apply(
        &mut connection,
        &name(TasksRecordKind::Project, "FOO"),
        Some(PROJECT),
        5,
    )
    .await
    .unwrap();
    let parent_missing = apply(&mut connection, &child, Some(r#"{"parent":"release"}"#), 6).await;
    assert!(matches!(
        parent_missing,
        Err(ReplicaApplyRefusal::MissingReference(_))
    ));
    let member = name(TasksRecordKind::TaskGroupMember, "FOO-0003");
    let group_missing = apply(&mut connection, &member, Some(r#"{"group":"docs"}"#), 6).await;
    assert!(matches!(
        group_missing,
        Err(ReplicaApplyRefusal::MissingReference(_))
    ));

    apply(&mut connection, &child, Some(r#"{"parent":null}"#), 7)
        .await
        .unwrap();
    apply(&mut connection, &member, Some(r#"{"group":"docs"}"#), 7)
        .await
        .unwrap();
    let grouped: i64 = sqlx::query_scalar("SELECT count(*) FROM tasks_task_group_members")
        .fetch_one(&mut *connection)
        .await
        .unwrap();
    assert_eq!(grouped, 1);
}

#[tokio::test]
async fn a_cycle_two_boxes_made_detaches_its_first_group_as_this_boxs_write() {
    let (pool, _directory) = crate::database::migrated_test_database().await.unwrap();
    let mut connection = applying(&pool).await;
    apply(
        &mut connection,
        &name(TasksRecordKind::Project, "FOO"),
        Some(PROJECT),
        5,
    )
    .await
    .unwrap();
    let alpha = name(TasksRecordKind::TaskGroup, "FOO/alpha");
    let beta = name(TasksRecordKind::TaskGroup, "FOO/beta");
    apply(&mut connection, &beta, Some(r#"{"parent":null}"#), 6)
        .await
        .unwrap();
    apply(&mut connection, &alpha, Some(r#"{"parent":"beta"}"#), 7)
        .await
        .unwrap();

    apply(&mut connection, &beta, Some(r#"{"parent":"alpha"}"#), 8)
        .await
        .unwrap();

    let parents: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT task_group.name, parent.name FROM tasks_task_groups AS task_group \
         LEFT JOIN tasks_task_groups AS parent ON parent.id = task_group.parent_id \
         ORDER BY task_group.name",
    )
    .fetch_all(&mut *connection)
    .await
    .unwrap();
    assert_eq!(
        parents,
        [
            ("alpha".into(), None),
            ("beta".into(), Some("alpha".into()))
        ]
    );
    assert_eq!(
        local_stamps(&mut connection).await,
        [("tasks.task_group".into(), "FOO/alpha".into(), false)]
    );
}

#[tokio::test]
async fn a_deleted_project_takes_its_records_with_the_deletions_version() {
    let (pool, _directory) = crate::database::migrated_test_database().await.unwrap();
    let mut connection = applying(&pool).await;
    apply(
        &mut connection,
        &name(TasksRecordKind::Project, "FOO"),
        Some(PROJECT),
        5,
    )
    .await
    .unwrap();
    apply(
        &mut connection,
        &name(TasksRecordKind::TaskGroup, "FOO/docs"),
        Some(r#"{"parent":null}"#),
        6,
    )
    .await
    .unwrap();

    apply(
        &mut connection,
        &name(TasksRecordKind::Project, "FOO"),
        None,
        9,
    )
    .await
    .unwrap();

    let removed: Vec<(String, i64, bool)> =
        sqlx::query_as("SELECT kind, version_hlc, deleted FROM replica_record ORDER BY kind")
            .fetch_all(&mut *connection)
            .await
            .unwrap();
    assert!(
        removed.contains(&("tasks.task_group".into(), 9, true)),
        "{removed:?}"
    );
    let projects: i64 = sqlx::query_scalar("SELECT count(*) FROM tasks_project_settings")
        .fetch_one(&mut *connection)
        .await
        .unwrap();
    assert_eq!(projects, 0);
}

#[tokio::test]
async fn task_numbers_merge_by_maximum() {
    let (pool, _directory) = crate::database::migrated_test_database().await.unwrap();
    let mut connection = applying(&pool).await;
    apply(
        &mut connection,
        &name(TasksRecordKind::Project, "FOO"),
        Some(PROJECT),
        5,
    )
    .await
    .unwrap();
    let number = name(TasksRecordKind::TaskNumber, "FOO");

    apply(&mut connection, &number, Some("12"), 6)
        .await
        .unwrap();
    apply(&mut connection, &number, Some("7"), 7).await.unwrap();

    let held: i64 = sqlx::query_scalar("SELECT last_task_number FROM tasks_project_settings")
        .fetch_one(&mut *connection)
        .await
        .unwrap();
    assert_eq!(held, 12);
}

#[test]
fn home_relative_paths_keep_paths_outside_home_as_they_are() {
    let home = HomeDirectory::new(HOME.into());
    assert_eq!(
        home_relative_path("/home/u/tasks/foo", &home),
        "~/tasks/foo"
    );
    assert_eq!(home_relative_path("/srv/tasks", &home), "/srv/tasks");
    assert_eq!(home_relative_path("/home/u", &home), "/home/u");
}

#[test]
fn every_kind_reads_back_from_its_name() {
    for kind in TasksRecordKind::ALL {
        assert_eq!(TasksRecordKind::parse(kind.as_str()), Some(kind));
    }
}
