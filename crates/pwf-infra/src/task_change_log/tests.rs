use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    num::NonZeroUsize,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use pwf_application::{
    ports::task_change_log::{NewTaskRequest, TaskChangeLog, TaskChangeLogError},
    task::{
        import_task_file_changes::{self, ImportTaskFileChanges, ImportTaskFileChangesError},
        read_task_changes::{self, ReadTaskChanges, ReadTaskChangesError},
    },
};
use pwf_models::{
    project::{
        HomeDirectory, Project, ProjectName, ProjectTasks, ProjectTasksKind, ProjectTasksPath,
    },
    revision::ContentRevision,
    task::{TaskId, TaskStatus},
};
use pwf_wire::{
    change::{
        BoxName, ChangeRecordedAt, ChangeSeq, NewTaskChange, RequestFingerprint, RequestId,
        TaskChange, TaskChangeKind, TaskChangeOrigin, TaskRequest,
    },
    task::TaskMutationSummary,
};

use super::SqliteTaskChangeLog;

const STARTUP_FIRST_SOURCE: &str =
    "---\nid: FOO-0001\ntitle: First\nstatus: active\n---\n\nOriginal bytes.\n";
const STARTUP_LATER_SOURCE: &str =
    "---\nid: FOO-0002\ntitle: Later\nstatus: active\n---\n\nPresent on disk.\n";

fn task_id(raw: &str) -> TaskId {
    TaskId::try_new(raw).unwrap()
}

fn requested(raw: &str, kind: TaskChangeKind, request_id: Option<&str>) -> NewTaskChange {
    NewTaskChange {
        task_id: task_id(raw),
        kind,
        status: Some(TaskStatus::Active),
        revision: (kind != TaskChangeKind::Deleted)
            .then(|| ContentRevision::try_new("ab".repeat(32)).unwrap()),
        origin: TaskChangeOrigin::Request {
            box_name: Some(BoxName::try_new("laptop").unwrap()),
            request_id: request_id.map(|id| RequestId::try_new(id).unwrap()),
        },
    }
}

fn request(id: &str, fingerprint: char, task: &str) -> NewTaskRequest {
    NewTaskRequest {
        request: TaskRequest {
            id: RequestId::try_new(id).unwrap(),
            fingerprint: RequestFingerprint::try_new(fingerprint.to_string().repeat(64)).unwrap(),
        },
        task: TaskMutationSummary {
            id: task_id(task),
            title: "first".into(),
            status: TaskStatus::Active,
        },
    }
}

fn page(limit: usize) -> NonZeroUsize {
    NonZeroUsize::new(limit).unwrap()
}

fn startup_project(directory: &Path) -> Project {
    Project {
        id: "FOO".parse().unwrap(),
        title: ProjectName::try_new("foo").unwrap(),
        source: None,
        tasks: ProjectTasks::new(
            ProjectTasksKind::Directory,
            ProjectTasksPath::try_new(directory.to_string_lossy()).unwrap(),
        ),
        obsidian_vault: None,
        created_at: "2026-09-01T00:00:00Z".parse().unwrap(),
        status: pwf_models::project::ProjectStatus::Active,
        snapshot_enabled: false,
        landing: pwf_models::project::ProjectLanding::Off,
    }
}

fn startup_files() -> (tempfile::TempDir, crate::obsidian::ObsidianStore, Project) {
    let directory = tempfile::tempdir().unwrap();
    fs::write(directory.path().join("FOO-0001.md"), STARTUP_FIRST_SOURCE).unwrap();
    fs::write(directory.path().join("FOO-0002.md"), STARTUP_LATER_SOURCE).unwrap();
    let files =
        crate::obsidian::ObsidianStore::new(HomeDirectory::new(directory.path().to_path_buf()));
    let project = startup_project(directory.path());
    (directory, files, project)
}

fn startup_created_change(id: &str, source: &str) -> NewTaskChange {
    let mut change = requested(id, TaskChangeKind::Created, None);
    change.revision = Some(crate::file_transaction::content_revision(source.as_bytes()));
    change
}

#[tokio::test]
async fn batch_reads_only_latest_requested_changes_without_a_bind_count_limit() {
    let (pool, _directory) = crate::database::migrated_test_database().await.unwrap();
    let log = SqliteTaskChangeLog::new(pool);
    assert_eq!(
        log.latest_changes(&BTreeSet::new()).await.unwrap(),
        BTreeMap::new()
    );
    log.record(requested("FOO-0001", TaskChangeKind::Created, None), None)
        .await
        .unwrap();
    let deleted = log
        .record(requested("FOO-0002", TaskChangeKind::Deleted, None), None)
        .await
        .unwrap();
    let updated = log
        .record(requested("FOO-0001", TaskChangeKind::Updated, None), None)
        .await
        .unwrap();
    log.record(requested("BAR-0001", TaskChangeKind::Created, None), None)
        .await
        .unwrap();
    let mut ids: BTreeSet<_> = (1..=2048)
        .map(|number| task_id(&format!("PWF-{number:04}")))
        .collect();
    ids.extend([task_id("FOO-0001"), task_id("FOO-0002")]);

    let latest = log.latest_changes(&ids).await.unwrap();

    assert_eq!(
        latest,
        BTreeMap::from([
            (updated.task_id.clone(), updated),
            (deleted.task_id.clone(), deleted)
        ])
    );
}

#[tokio::test]
async fn startup_discards_batched_history_after_an_append_prunes_a_later_deletion() {
    let (pool, _directory) = crate::database::migrated_test_database().await.unwrap();
    let (directory, files, project) = startup_files();
    let log = SqliteTaskChangeLog::new(pool.clone());
    log.record(requested("FOO-0002", TaskChangeKind::Deleted, None), None)
        .await
        .unwrap();
    log.record(
        startup_created_change("FOO-0001", STARTUP_FIRST_SOURCE),
        None,
    )
    .await
    .unwrap();
    sqlx::query("UPDATE tasks_task_changes SET recorded_at = '2020-01-01T00:00:00.000Z' WHERE task_id = 'FOO-0002'").execute(&pool).await.unwrap();
    fs::write(
        directory.path().join("FOO-0001.md"),
        format!("{STARTUP_FIRST_SOURCE}Offline edit.\n"),
    )
    .unwrap();

    let imported = import_task_file_changes::execute(
        ImportTaskFileChanges {
            project: &project,
            previous: None,
        },
        &files,
        &log,
    )
    .await
    .unwrap();

    assert_eq!(imported.changes.len(), 1);
    assert_eq!(imported.changes[0].task_id, task_id("FOO-0001"));
    assert_eq!(imported.changes[0].kind, TaskChangeKind::Updated);
    assert_eq!(log.latest_change(&task_id("FOO-0002")).await.unwrap(), None);
}

#[tokio::test]
async fn startup_batch_failure_reports_no_committed_changes() {
    let (pool, _directory) = crate::database::migrated_test_database().await.unwrap();
    let (_directory, files, project) = startup_files();
    let log = SqliteTaskChangeLog::new(pool.clone());
    log.record(
        startup_created_change("FOO-0001", STARTUP_FIRST_SOURCE),
        None,
    )
    .await
    .unwrap();
    log.record(
        startup_created_change("FOO-0002", STARTUP_LATER_SOURCE),
        None,
    )
    .await
    .unwrap();
    sqlx::query("UPDATE tasks_task_changes SET recorded_at = 'invalid' WHERE task_id = 'FOO-0001'")
        .execute(&pool)
        .await
        .unwrap();

    let error = import_task_file_changes::execute(
        ImportTaskFileChanges {
            project: &project,
            previous: None,
        },
        &files,
        &log,
    )
    .await
    .unwrap_err();

    assert!(
        matches!(error, ImportTaskFileChangesError::Log { ref committed_changes, .. } if committed_changes.is_empty())
    );
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tasks_task_changes")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 2);
}

#[tokio::test]
async fn startup_lookup_failure_after_an_append_reports_the_committed_prefix() {
    let (pool, _directory) = crate::database::migrated_test_database().await.unwrap();
    let (directory, files, project) = startup_files();
    let log = SqliteTaskChangeLog::new(pool.clone());
    log.record(
        startup_created_change("FOO-0001", STARTUP_FIRST_SOURCE),
        None,
    )
    .await
    .unwrap();
    log.record(
        startup_created_change("FOO-0002", STARTUP_LATER_SOURCE),
        None,
    )
    .await
    .unwrap();
    sqlx::query(
        "CREATE TRIGGER invalidate_later_history AFTER INSERT ON tasks_task_changes
        WHEN NEW.task_id = 'FOO-0001' AND NEW.origin = 'file'
        BEGIN UPDATE tasks_task_changes SET recorded_at = 'invalid' WHERE task_id = 'FOO-0002'; END",
    )
    .execute(&pool)
    .await
    .unwrap();
    fs::write(
        directory.path().join("FOO-0001.md"),
        format!("{STARTUP_FIRST_SOURCE}Offline edit.\n"),
    )
    .unwrap();

    let error = import_task_file_changes::execute(
        ImportTaskFileChanges {
            project: &project,
            previous: None,
        },
        &files,
        &log,
    )
    .await
    .unwrap_err();

    assert!(
        matches!(error, ImportTaskFileChangesError::Log { ref committed_changes, .. }
        if committed_changes.len() == 1 && committed_changes[0].task_id == task_id("FOO-0001")
            && committed_changes[0].kind == TaskChangeKind::Updated)
    );
    assert_eq!(
        log.latest_change(&task_id("FOO-0001"))
            .await
            .unwrap()
            .unwrap()
            .kind,
        TaskChangeKind::Updated
    );
}

async fn prune_history_after_release(
    prune: bool,
    writer: SqliteTaskChangeLog,
    sender: tokio::sync::mpsc::Sender<Result<TaskChange, TaskChangeLogError>>,
) -> Result<bool, sqlx::Error> {
    if prune {
        let recorded = writer
            .record(requested("FOO-0002", TaskChangeKind::Created, None), None)
            .await;
        let _ = sender.send(recorded).await;
    }
    Ok(true)
}

#[tokio::test]
async fn changes_are_sequenced_attributed_and_read_after_a_cursor() {
    let (pool, _directory) = crate::database::migrated_test_database().await.unwrap();
    let log = SqliteTaskChangeLog::new(pool);
    let empty = log.read_page(None, page(1)).await.unwrap().bounds;
    assert_eq!((empty.first, empty.head), (None, ChangeSeq::BEFORE_FIRST));

    let created = log
        .record(
            requested("FOO-0001", TaskChangeKind::Created, Some("req-1")),
            Some(request("req-1", 'a', "FOO-0001")),
        )
        .await
        .unwrap();
    let edited = log
        .record(
            NewTaskChange {
                origin: TaskChangeOrigin::File,
                ..requested("FOO-0001", TaskChangeKind::Updated, None)
            },
            None,
        )
        .await
        .unwrap();
    let deleted = log
        .record(requested("FOO-0002", TaskChangeKind::Deleted, None), None)
        .await
        .unwrap();

    assert_eq!(
        [created.seq, edited.seq, deleted.seq].map(ChangeSeq::get),
        [1, 2, 3]
    );
    assert_eq!(
        log.read_page(Some(created.seq), page(10))
            .await
            .unwrap()
            .changes,
        [edited.clone(), deleted.clone()]
    );
    assert_eq!(
        log.read_page(Some(ChangeSeq::BEFORE_FIRST), page(1))
            .await
            .unwrap()
            .changes,
        std::slice::from_ref(&created)
    );
    assert_eq!(
        log.latest_change(&task_id("FOO-0001")).await.unwrap(),
        Some(edited)
    );
    assert_eq!(log.latest_change(&task_id("FOO-0003")).await.unwrap(), None);
    let snapshot = log.read_page(None, page(1)).await.unwrap();
    assert_eq!(snapshot.changes, []);
    let bounds = snapshot.bounds;
    assert_eq!(
        (bounds.first, bounds.head),
        (Some(created.seq), deleted.seq)
    );
}

#[tokio::test]
async fn application_pages_start_at_the_head_and_reject_future_cursors() {
    let (pool, _directory) = crate::database::migrated_test_database().await.unwrap();
    let log = SqliteTaskChangeLog::new(pool);
    let latest = log
        .record(requested("FOO-0001", TaskChangeKind::Created, None), None)
        .await
        .unwrap();
    let from_head = read_task_changes::execute(
        &ReadTaskChanges {
            after: None,
            limit: page(10),
        },
        &log,
    )
    .await
    .unwrap();
    assert_eq!(from_head.after, latest.seq);
    assert_eq!(from_head.changes, []);

    let future = ChangeSeq::new(u64::MAX);
    let error = read_task_changes::execute(
        &ReadTaskChanges {
            after: Some(future),
            limit: page(10),
        },
        &log,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error,
        ReadTaskChangesError::OutOfRange { after, bounds }
            if after == future && bounds.head == latest.seq
    ));
}

#[tokio::test]
async fn request_results_keep_the_first_outcome() {
    let (pool, _directory) = crate::database::migrated_test_database().await.unwrap();
    let log = SqliteTaskChangeLog::new(pool);
    let id = RequestId::try_new("req-1").unwrap();
    assert_eq!(log.find_request(&id).await.unwrap(), None);

    for (fingerprint, task) in [('a', "FOO-0001"), ('b', "FOO-0002")] {
        log.record(
            requested(task, TaskChangeKind::Created, Some("req-1")),
            Some(request("req-1", fingerprint, task)),
        )
        .await
        .unwrap();
    }

    let recorded = log.find_request(&id).await.unwrap().unwrap();
    assert_eq!(recorded.fingerprint.as_ref(), "a".repeat(64));
    assert_eq!(recorded.task.id, task_id("FOO-0001"));
}

#[tokio::test]
async fn expired_request_ids_record_the_new_outcome() {
    let (pool, _directory) = crate::database::migrated_test_database().await.unwrap();
    let log = SqliteTaskChangeLog::new(pool.clone());
    let id = RequestId::try_new("req-1").unwrap();
    log.record(
        requested("FOO-0001", TaskChangeKind::Created, Some("req-1")),
        Some(request("req-1", 'a', "FOO-0001")),
    )
    .await
    .unwrap();
    sqlx::query("UPDATE tasks_task_requests SET recorded_at = '2020-01-01T00:00:00.000Z'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(log.find_request(&id).await.unwrap(), None);

    log.record(
        requested("FOO-0002", TaskChangeKind::Created, Some("req-1")),
        Some(request("req-1", 'b', "FOO-0002")),
    )
    .await
    .unwrap();

    let recorded = log.find_request(&id).await.unwrap().unwrap();
    assert_eq!(recorded.fingerprint.as_ref(), "b".repeat(64));
    assert_eq!(recorded.task.id, task_id("FOO-0002"));
}

#[tokio::test]
async fn expired_history_is_pruned_without_lowering_the_head() {
    let (pool, _directory) = crate::database::migrated_test_database().await.unwrap();
    let log = SqliteTaskChangeLog::new(pool.clone());
    for (task, request_id) in [("FOO-0001", "req-1"), ("FOO-0002", "req-2")] {
        log.record(
            requested(task, TaskChangeKind::Created, Some(request_id)),
            Some(request(request_id, 'a', task)),
        )
        .await
        .unwrap();
    }
    sqlx::query("UPDATE tasks_task_changes SET recorded_at = '2020-01-01T00:00:00.000Z'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE tasks_task_requests SET recorded_at = '2020-01-01T00:00:00.000Z' WHERE request_id = 'req-1'",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        log.find_request(&RequestId::try_new("req-1").unwrap())
            .await
            .unwrap(),
        None
    );

    let current = log
        .record(requested("FOO-0003", TaskChangeKind::Created, None), None)
        .await
        .unwrap();

    let bounds = log.read_page(None, page(1)).await.unwrap().bounds;
    assert_eq!(
        (bounds.first, bounds.head),
        (Some(current.seq), current.seq)
    );
    assert!(!bounds.retains_after(ChangeSeq::BEFORE_FIRST));
    let remaining: Vec<String> = sqlx::query_scalar("SELECT request_id FROM tasks_task_requests")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(remaining, ["req-2"]);
}

#[tokio::test]
async fn reading_a_page_keeps_its_successor_when_another_connection_prunes_history() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("changes.sqlite3");
    crate::database::copy_migrated_database(&path)
        .await
        .unwrap();
    let migrations = crate::database::build_migration_pool(&path).await.unwrap();
    migrations.close().await;
    let pool = crate::database::build_pool(&path).await.unwrap();
    let writer = SqliteTaskChangeLog::new(pool.clone());
    let mut first = writer
        .record(requested("FOO-0001", TaskChangeKind::Created, None), None)
        .await
        .unwrap();
    sqlx::query("UPDATE tasks_task_changes SET recorded_at = '2020-01-01T00:00:00.000Z'")
        .execute(&pool)
        .await
        .unwrap();
    first.recorded_at = ChangeRecordedAt::try_new("2020-01-01T00:00:00.000Z").unwrap();

    let pruning_armed = Arc::new(AtomicBool::new(false));
    let pruning_armed_callback = Arc::clone(&pruning_armed);
    let (pruned_sender, mut pruned_receiver) = tokio::sync::mpsc::channel(1);
    let reader_pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .after_release(move |_connection, _metadata| {
            let prune = pruning_armed_callback.swap(false, Ordering::AcqRel);
            Box::pin(prune_history_after_release(
                prune,
                writer.clone(),
                pruned_sender.clone(),
            ))
        })
        .connect_with(pool.connect_options().as_ref().clone())
        .await
        .unwrap();
    let reader = SqliteTaskChangeLog::new(reader_pool);
    let query = ReadTaskChanges {
        after: Some(ChangeSeq::BEFORE_FIRST),
        limit: page(10),
    };

    // Prune before the reader's first released connection can serve another query.
    pruning_armed.store(true, Ordering::Release);
    let read = read_task_changes::execute(&query, &reader).await.unwrap();
    let appended = tokio::time::timeout(Duration::from_secs(5), pruned_receiver.recv())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(read.changes, [first]);
    let error = read_task_changes::execute(&query, &reader)
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        ReadTaskChangesError::OutOfRange { bounds, .. } if bounds.first == Some(appended.seq)
    ));
}
