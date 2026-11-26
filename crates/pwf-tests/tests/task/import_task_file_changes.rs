use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroUsize,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use pwf_application::{
    ports::{
        task_change_log::{NewTaskRequest, TaskChangeLog, TaskChangeLogError, TaskChangeSnapshot},
        task_file_observer::{ObservedTaskFile, ObservedTaskFiles, TaskFileObserver},
    },
    task::import_task_file_changes::{self, ImportTaskFileChanges},
};
use pwf_models::{
    project::Project,
    revision::ContentRevision,
    task::{TaskId, TaskStatus},
};
use pwf_wire::change::{
    ChangeRecordedAt, ChangeSeq, NewTaskChange, RecordedTaskRequest, RequestId, TaskChange,
    TaskChangeBounds, TaskChangeKind, TaskChangeOrigin,
};

use crate::support::project;

#[derive(Default)]
struct MemoryLog {
    changes: Mutex<Vec<TaskChange>>,
    single_reads: AtomicUsize,
    batch_reads: AtomicUsize,
}

impl MemoryLog {
    fn kinds(&self) -> Vec<(String, TaskChangeKind, TaskChangeOrigin)> {
        self.changes
            .lock()
            .unwrap()
            .iter()
            .map(|change| {
                (
                    change.task_id.to_string(),
                    change.kind,
                    change.origin.clone(),
                )
            })
            .collect()
    }
}

impl TaskChangeLog for MemoryLog {
    fn find_request(
        &self,
        _id: &RequestId,
    ) -> impl Future<Output = Result<Option<RecordedTaskRequest>, TaskChangeLogError>> + Send {
        std::future::ready(Ok(None))
    }

    fn record(
        &self,
        change: NewTaskChange,
        _request: Option<NewTaskRequest>,
    ) -> impl Future<Output = Result<TaskChange, TaskChangeLogError>> + Send {
        let mut changes = self.changes.lock().unwrap();
        let recorded = TaskChange {
            seq: ChangeSeq::new(changes.len() as u64 + 1),
            recorded_at: ChangeRecordedAt::try_new("2026-10-11T18:00:00.000Z").unwrap(),
            task_id: change.task_id,
            kind: change.kind,
            status: change.status,
            revision: change.revision,
            origin: change.origin,
        };
        changes.push(recorded.clone());
        std::future::ready(Ok(recorded))
    }

    fn latest_change(
        &self,
        id: &TaskId,
    ) -> impl Future<Output = Result<Option<TaskChange>, TaskChangeLogError>> + Send {
        self.single_reads.fetch_add(1, Ordering::Relaxed);
        let latest = self
            .changes
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|change| &change.task_id == id)
            .cloned();
        std::future::ready(Ok(latest))
    }

    fn latest_changes(
        &self,
        ids: &BTreeSet<TaskId>,
    ) -> impl Future<Output = Result<BTreeMap<TaskId, TaskChange>, TaskChangeLogError>> + Send {
        self.batch_reads.fetch_add(1, Ordering::Relaxed);
        let changes = self.changes.lock().unwrap();
        let latest = ids
            .iter()
            .filter_map(|id| {
                changes
                    .iter()
                    .rev()
                    .find(|change| &change.task_id == id)
                    .map(|change| (id.clone(), change.clone()))
            })
            .collect();
        std::future::ready(Ok(latest))
    }

    fn read_page(
        &self,
        _after: Option<ChangeSeq>,
        _limit: NonZeroUsize,
    ) -> impl Future<Output = Result<TaskChangeSnapshot, TaskChangeLogError>> + Send {
        std::future::ready(Ok(TaskChangeSnapshot {
            bounds: TaskChangeBounds {
                first: None,
                head: ChangeSeq::BEFORE_FIRST,
            },
            changes: Vec::new(),
        }))
    }
}

struct Files(ObservedTaskFiles);

impl TaskFileObserver for Files {
    type Error = std::io::Error;

    fn observe_task_files(&self, _project: &Project) -> Result<ObservedTaskFiles, Self::Error> {
        Ok(self.0.clone())
    }
}

fn revision(byte: char) -> ContentRevision {
    ContentRevision::try_new(byte.to_string().repeat(64)).unwrap()
}

fn files(entries: &[(&str, char)], complete: bool) -> ObservedTaskFiles {
    ObservedTaskFiles {
        files: entries
            .iter()
            .map(|(id, byte)| {
                (
                    TaskId::try_new(*id).unwrap(),
                    ObservedTaskFile {
                        revision: revision(*byte),
                        status: Some(TaskStatus::Active),
                    },
                )
            })
            .collect(),
        complete,
    }
}

async fn import(
    log: &MemoryLog,
    previous: Option<&ObservedTaskFiles>,
    current: ObservedTaskFiles,
) -> ObservedTaskFiles {
    import_task_file_changes::execute(
        ImportTaskFileChanges {
            project: &project("FOO", "foo"),
            previous,
        },
        &Files(current),
        log,
    )
    .await
    .unwrap()
    .observed
}

fn request_change(id: &str, kind: TaskChangeKind, byte: Option<char>) -> NewTaskChange {
    NewTaskChange {
        task_id: TaskId::try_new(id).unwrap(),
        kind,
        status: Some(TaskStatus::Active),
        revision: byte.map(revision),
        origin: TaskChangeOrigin::Request {
            box_name: None,
            request_id: None,
        },
    }
}

#[tokio::test]
async fn first_import_records_only_drift_from_logged_tasks() {
    let log = MemoryLog::default();
    log.record(
        request_change("FOO-0001", TaskChangeKind::Created, Some('a')),
        None,
    )
    .await
    .unwrap();
    log.record(
        request_change("FOO-0002", TaskChangeKind::Created, Some('b')),
        None,
    )
    .await
    .unwrap();
    log.record(
        request_change("FOO-0003", TaskChangeKind::Deleted, None),
        None,
    )
    .await
    .unwrap();

    import(
        &log,
        None,
        files(
            &[
                ("FOO-0001", 'a'),
                ("FOO-0002", 'c'),
                ("FOO-0003", 'd'),
                ("FOO-0009", 'e'),
            ],
            true,
        ),
    )
    .await;

    assert_eq!(
        log.kinds()[3..],
        [
            (
                "FOO-0002".into(),
                TaskChangeKind::Updated,
                TaskChangeOrigin::File
            ),
            (
                "FOO-0003".into(),
                TaskChangeKind::Created,
                TaskChangeOrigin::File
            ),
        ]
    );
}

#[tokio::test]
async fn first_import_reads_the_log_in_batches_after_recording_drift() {
    let log = MemoryLog::default();
    let ids: Vec<String> = (1..=300).map(|number| format!("FOO-{number:04}")).collect();
    for id in &ids {
        log.record(request_change(id, TaskChangeKind::Created, Some('a')), None)
            .await
            .unwrap();
    }
    let observed: Vec<(&str, char)> = ids
        .iter()
        .enumerate()
        .map(|(index, id)| (id.as_str(), if index % 100 == 0 { 'b' } else { 'a' }))
        .collect();

    import(&log, None, files(&observed, true)).await;

    assert_eq!(log.kinds().len(), 303);
    assert_eq!(log.single_reads.load(Ordering::Relaxed), 0);
    assert!(log.batch_reads.load(Ordering::Relaxed) <= 6);
}

#[tokio::test]
async fn later_imports_record_edits_creations_and_deletions_except_logged_writes() {
    let log = MemoryLog::default();
    let baseline = import(
        &log,
        None,
        files(
            &[("FOO-0001", 'a'), ("FOO-0002", 'b'), ("FOO-0003", 'c')],
            true,
        ),
    )
    .await;
    assert_eq!(log.kinds(), []);
    log.record(
        request_change("FOO-0003", TaskChangeKind::Updated, Some('d')),
        None,
    )
    .await
    .unwrap();

    let next = import(
        &log,
        Some(&baseline),
        files(
            &[("FOO-0001", '9'), ("FOO-0003", 'd'), ("FOO-0004", 'e')],
            true,
        ),
    )
    .await;
    let incomplete = files(&[("FOO-0004", 'e')], false);
    import(&log, Some(&next), incomplete).await;

    assert_eq!(
        log.kinds()[1..],
        [
            (
                "FOO-0001".into(),
                TaskChangeKind::Updated,
                TaskChangeOrigin::File
            ),
            (
                "FOO-0004".into(),
                TaskChangeKind::Created,
                TaskChangeOrigin::File
            ),
            (
                "FOO-0002".into(),
                TaskChangeKind::Deleted,
                TaskChangeOrigin::File
            ),
        ]
    );
}

#[tokio::test]
async fn incomplete_imports_defer_deletions_until_the_next_complete_observation() {
    let log = MemoryLog::default();
    let baseline = import(
        &log,
        None,
        files(&[("FOO-0001", 'a'), ("FOO-0002", 'b')], true),
    )
    .await;
    let incomplete = import(&log, Some(&baseline), files(&[("FOO-0002", 'c')], false)).await;
    assert_eq!(
        log.kinds(),
        [(
            "FOO-0002".into(),
            TaskChangeKind::Updated,
            TaskChangeOrigin::File
        )]
    );

    let complete = import(&log, Some(&incomplete), files(&[("FOO-0002", 'c')], true)).await;
    import(&log, Some(&complete), files(&[("FOO-0002", 'c')], true)).await;
    assert_eq!(
        log.kinds(),
        [
            (
                "FOO-0002".into(),
                TaskChangeKind::Updated,
                TaskChangeOrigin::File
            ),
            (
                "FOO-0001".into(),
                TaskChangeKind::Deleted,
                TaskChangeOrigin::File
            ),
        ]
    );
}

#[tokio::test]
async fn edits_of_logged_tasks_are_updates_even_before_their_file_was_observed() {
    let log = MemoryLog::default();
    let empty = import(&log, None, files(&[], true)).await;
    log.record(
        request_change("FOO-0001", TaskChangeKind::Created, Some('a')),
        None,
    )
    .await
    .unwrap();

    import(&log, Some(&empty), files(&[("FOO-0001", 'b')], true)).await;

    assert_eq!(
        log.kinds()[1..],
        [(
            "FOO-0001".into(),
            TaskChangeKind::Updated,
            TaskChangeOrigin::File
        )]
    );
}
