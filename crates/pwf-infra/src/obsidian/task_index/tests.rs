use std::{cell::Cell, fs, io, panic::AssertUnwindSafe};

use notify::event::{DataChange, Flag, MetadataKind, RenameMode};
use pwf_application::ports::task_vault::{TaskGraphRecord, TaskSummaryRecord};
use pwf_models::task::{TaskId, TaskStatus};
use pwf_wire::task::RawTaskTags;

use super::*;

fn unique_path(file: &TaskFile) -> Option<&Path> {
    match &file.location {
        TaskFileLocation::Unique(path) => Some(path),
        TaskFileLocation::Duplicated(_) => None,
    }
}

fn directory(parent: &Path, name: &str) -> PathBuf {
    let directory = parent.join(name);
    fs::create_dir_all(&directory).unwrap();
    directory
}

fn task(directory: &Path, number: u16, title_bytes: usize) -> TaskFile {
    let raw_id = format!("FOO-{number:04}");
    let id = TaskId::try_new(raw_id.as_str()).unwrap();
    TaskFile {
        location: TaskFileLocation::Unique(directory.join(format!("{id}.md"))),
        graph: Ok(Arc::new(TaskGraphRecord {
            title: String::new(),
            status: TaskStatus::Active,
            blocked_by: pwf_wire::task::StoredBlockedBy::Absent,
        })),
        summary: Some(Box::new(TaskSummaryRecord {
            id: id.clone(),
            locator: pwf_wire::task::TaskFilePath::new(directory.join(format!("{id}.md"))),
            title: "x".repeat(title_bytes).into_boxed_str().into_string(),
            status: TaskStatus::Active,
            created_at: Some("2026-01-01T00:00:00Z".parse().unwrap()),
            effort: None,
            priority: None,
            tags: None,
        })),
        id,
    }
}

fn summaries(directory: &Path, title_bytes: usize) -> Vec<TaskFile> {
    vec![task(directory, 1, title_bytes)]
}

fn unexpected_scan() -> Result<Vec<TaskFile>, ObsidianStoreError> {
    Err(ObsidianStoreError::ReadTaskFile {
        source: io::Error::other("cached read performed a new scan"),
    })
}

fn modified() -> Event {
    Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Content)))
        .add_path(PathBuf::from("vault/tasks/FOO-0001.md"))
}

fn watch_users(state: &IndexState, path: &Path) -> Option<usize> {
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    state
        .watches
        .iter()
        .find_map(|(watched, users)| (*watched == canonical).then_some(*users))
}

impl TaskIndex {
    pub(in crate::obsidian) fn assert_retained_usage(&self, directories: usize, watches: usize) {
        let state = self.state.lock().unwrap();
        assert_eq!(state.entries.len(), directories);
        assert_eq!(state.watches.len(), watches);
        let accounted_bytes = state.accounted_bytes();
        assert!(accounted_bytes <= INDEX_BYTES_MAX);
    }
}

#[test]
fn exact_budget_includes_both_arc_headers_and_reserved_capacity() {
    let root = tempfile::tempdir().unwrap();
    let directory = directory(root.path(), "tasks");
    let watch_paths = WatchPaths::new(&directory, root.path()).unwrap();
    let index = TaskIndex::new();
    let overhead = {
        let state = index.state.lock().unwrap();
        size_of::<TaskIndex>()
            + size_of::<Mutex<Changes>>()
            + CHANGE_PATH_COUNT_MAX * size_of::<ChangedPath>()
            + CHANGE_PATH_BYTES_MAX
            + 4 * size_of::<usize>()
            + state.entries.capacity() * size_of::<Entry>()
            + state.watches.capacity() * size_of::<(PathBuf, usize)>()
    };
    let padding_bytes = INDEX_BYTES_MAX
        - overhead
        - 2 * watch_paths.allocated_bytes()
        - entry_bytes(&directory, &summaries(&directory, 0));

    let first = index
        .read(&directory, || Ok(summaries(&directory, padding_bytes)))
        .unwrap();
    let second = index.read(&directory, unexpected_scan).unwrap();
    assert!(Arc::ptr_eq(&first, &second));
    assert_eq!(
        index.state.lock().unwrap().accounted_bytes(),
        INDEX_BYTES_MAX
    );
    drop((first, second));

    index.invalidate(&directory);
    let fresh = index
        .read(&directory, || Ok(summaries(&directory, padding_bytes + 1)))
        .unwrap();
    assert_eq!(fresh.len(), 1);
    let state = index.state.lock().unwrap();
    assert!(state.entries.is_empty());
    assert_eq!(state.watches, Vec::<(std::path::PathBuf, usize)>::new());
}

#[test]
fn oversized_summaries_and_title_capacity_stay_uncached() {
    let root = tempfile::tempdir().unwrap();
    let retained = directory(root.path(), "retained");
    let oversized = directory(root.path(), "oversized");
    let index = TaskIndex::new();
    index
        .read(&retained, || Ok(summaries(&retained, 0)))
        .unwrap();

    let large = index
        .read(&oversized, || {
            Ok(vec![
                task(&oversized, 1, INDEX_BYTES_MAX / 2),
                task(&oversized, 2, INDEX_BYTES_MAX / 2),
            ])
        })
        .unwrap();
    assert_eq!(large.len(), 2);
    let large_title = index
        .read(&oversized, || {
            let mut note = task(&oversized, 1, INDEX_BYTES_MAX / 2);
            let mut title = String::with_capacity(INDEX_BYTES_MAX);
            title.push('x');
            note.summary.as_mut().unwrap().title = title;
            Ok(vec![note])
        })
        .unwrap();
    assert_eq!(large_title.len(), 1);

    let state = index.state.lock().unwrap();
    assert_eq!(state.entries.len(), 1);
    assert_eq!(state.entries[0].directory, retained);
    assert_eq!(watch_users(&state, root.path()), Some(1));
    assert_eq!(watch_users(&state, &oversized), None);
    assert!(state.accounted_bytes() <= INDEX_BYTES_MAX);
}

#[test]
fn byte_pressure_evicts_oldest_and_releases_its_watch() {
    let root = tempfile::tempdir().unwrap();
    let directories: Vec<_> = (0..3)
        .map(|number| directory(root.path(), &format!("tasks-{number}")))
        .collect();
    let index = TaskIndex::new();
    for directory in &directories {
        index
            .read(directory, || {
                Ok(summaries(directory, INDEX_BYTES_MAX * 2 / 5))
            })
            .unwrap();
        assert!(index.state.lock().unwrap().accounted_bytes() <= INDEX_BYTES_MAX);
    }
    let state = index.state.lock().unwrap();
    assert_eq!(state.entries.len(), 2);
    assert_eq!(state.entries[0].directory, directories[1]);
    assert_eq!(state.entries[1].directory, directories[2]);
    assert_eq!(watch_users(&state, &directories[0]), None);
    assert_eq!(watch_users(&state, root.path()), Some(2));
}

#[test]
fn directory_pressure_caps_watches_and_hits_do_not_change_eviction_order() {
    let root = tempfile::tempdir().unwrap();
    let directories: Vec<_> = (0..=DIRECTORY_COUNT_MAX)
        .map(|number| directory(root.path(), &format!("parent-{number}/tasks")))
        .collect();
    let index = TaskIndex::new();
    for directory in &directories[..DIRECTORY_COUNT_MAX] {
        index
            .read(directory, || Ok(summaries(directory, 0)))
            .unwrap();
    }
    for directory in &directories[..DIRECTORY_COUNT_MAX] {
        index.read(directory, unexpected_scan).unwrap();
    }
    index.read(&directories[0], unexpected_scan).unwrap();
    // Each directory without a `done/` folder watches itself and its parent.
    assert_eq!(
        index.state.lock().unwrap().watches.len(),
        DIRECTORY_COUNT_MAX * 2
    );

    let newest = &directories[DIRECTORY_COUNT_MAX];
    index.read(newest, || Ok(summaries(newest, 0))).unwrap();
    let state = index.state.lock().unwrap();
    assert_eq!(state.entries.len(), DIRECTORY_COUNT_MAX);
    assert_eq!(state.watches.len(), DIRECTORY_COUNT_MAX * 2);
    assert_eq!(state.entries[0].directory, directories[1]);
    assert_eq!(watch_users(&state, &directories[0]), None);
    assert_eq!(watch_users(&state, directories[0].parent().unwrap()), None);
    assert!(state.accounted_bytes() <= INDEX_BYTES_MAX);
}

#[test]
fn own_invalidation_preserves_a_directory_watched_as_another_entries_parent() {
    let root = tempfile::tempdir().unwrap();
    let parent = directory(root.path(), "tasks");
    let child = directory(&parent, "child");
    let index = TaskIndex::new();
    index.read(&parent, || Ok(summaries(&parent, 0))).unwrap();
    let before = index.read(&child, || Ok(summaries(&child, 0))).unwrap();
    assert_eq!(watch_users(&index.state.lock().unwrap(), &parent), Some(2));

    index.invalidate(&parent);
    assert_eq!(watch_users(&index.state.lock().unwrap(), &parent), Some(1));
    let after = index.read(&child, unexpected_scan).unwrap();
    assert!(Arc::ptr_eq(&before, &after));
    let scans = Cell::new(0);
    index
        .read(&parent, || {
            scans.set(scans.get() + 1);
            Ok(summaries(&parent, 0))
        })
        .unwrap();
    assert_eq!(scans.get(), 1);

    index.invalidate(&child);
    assert_eq!(watch_users(&index.state.lock().unwrap(), &parent), Some(1));
    index.invalidate(&parent);
    let state = index.state.lock().unwrap();
    assert!(state.entries.is_empty());
    assert_eq!(state.watches, Vec::<(std::path::PathBuf, usize)>::new());
    assert!(state.watcher.is_some());
}

#[test]
fn unavailable_watcher_always_scans_fresh() {
    let root = tempfile::tempdir().unwrap();
    let index = TaskIndex::new();
    index.state.lock().unwrap().disable();
    let scans = Cell::new(0);
    for _ in 0..2 {
        index
            .read(root.path(), || {
                scans.set(scans.get() + 1);
                Ok(summaries(root.path(), 0))
            })
            .unwrap();
    }
    assert_eq!(scans.get(), 2);
    let state = index.state.lock().unwrap();
    assert!(state.entries.is_empty());
    assert_eq!(state.watches, Vec::<(std::path::PathBuf, usize)>::new());
}

#[test]
fn scan_errors_release_watches_and_are_retried() {
    let root = tempfile::tempdir().unwrap();
    let directory = directory(root.path(), "tasks");
    let index = TaskIndex::new();
    let failed = index.read(&directory, || {
        Err(ObsidianStoreError::ReadTaskFile {
            source: io::Error::new(io::ErrorKind::PermissionDenied, "blocked"),
        })
    });
    assert!(
        matches!(failed, Err(ObsidianStoreError::ReadTaskFile { source })
        if source.kind() == io::ErrorKind::PermissionDenied)
    );
    assert!(index.state.lock().unwrap().entries.is_empty());
    assert_eq!(
        index.state.lock().unwrap().watches,
        Vec::<(std::path::PathBuf, usize)>::new()
    );

    index
        .read(&directory, || Ok(summaries(&directory, 0)))
        .unwrap();
    assert_eq!(index.state.lock().unwrap().entries.len(), 1);
}

#[test]
fn watcher_errors_bypass_debounce_and_drop_retained_state() {
    let root = tempfile::tempdir().unwrap();
    let directory = directory(root.path(), "tasks");
    let index = TaskIndex::new();
    let before = index
        .read(&directory, || Ok(summaries(&directory, 0)))
        .unwrap();
    index
        .changes
        .lock()
        .unwrap()
        .observe(Err(notify::Error::io(io::Error::other("watch failed"))));

    let after = index
        .read(&directory, || Ok(summaries(&directory, 0)))
        .unwrap();
    assert!(!Arc::ptr_eq(&before, &after));
    let state = index.state.lock().unwrap();
    assert!(state.entries.is_empty());
    assert_eq!(state.watches, Vec::<(std::path::PathBuf, usize)>::new());
    assert!(state.watcher.is_none());
}

#[test]
fn missing_os_watch_keeps_other_directories_cached_and_watched() {
    let root = tempfile::tempdir().unwrap();
    let directory = directory(root.path(), "tasks");
    let retained = root.path().join("retained");
    fs::create_dir(&retained).unwrap();
    let index = TaskIndex::new();
    index
        .read(&directory, || Ok(summaries(&directory, 0)))
        .unwrap();
    let before = index
        .read(&retained, || Ok(summaries(&retained, 0)))
        .unwrap();
    index
        .state
        .lock()
        .unwrap()
        .watcher
        .as_mut()
        .unwrap()
        .unwatch(&directory.canonicalize().unwrap())
        .unwrap();

    index.invalidate(&directory);
    let after = index.read(&retained, unexpected_scan).unwrap();
    assert!(Arc::ptr_eq(&before, &after));
    let state = index.state.lock().unwrap();
    assert_eq!(state.entries.len(), 1);
    assert_eq!(state.watches.len(), 2);
    assert_eq!(watch_users(&state, &directory), None);
    assert_eq!(watch_users(&state, root.path()), Some(1));
    assert!(state.watcher.is_some());
}

#[test]
fn summary_optional_string_capacity_and_compact_tags_count_toward_budget() {
    let root = tempfile::tempdir().unwrap();
    let directory = directory(root.path(), "tasks");
    let index = TaskIndex::new();
    let fresh = index
        .read(&directory, || {
            let mut note = task(&directory, 1, 0);
            let summary = note.summary.as_mut().unwrap();
            let mut effort = String::with_capacity(INDEX_BYTES_MAX / 2);
            effort.push_str("small");
            let mut priority = String::with_capacity(INDEX_BYTES_MAX / 2);
            priority.push_str("low");
            summary.effort = Some(effort);
            summary.priority = Some(priority);
            Ok(vec![note])
        })
        .unwrap();
    assert_eq!(fresh.len(), 1);
    assert!(index.state.lock().unwrap().entries.is_empty());

    index
        .read(&directory, || {
            let mut note = task(&directory, 1, 0);
            note.summary.as_mut().unwrap().tags = Some(RawTaskTags::new(
                "x".repeat(INDEX_BYTES_MAX).into_boxed_str().into_string(),
            ));
            Ok(vec![note])
        })
        .unwrap();
    let state = index.state.lock().unwrap();
    assert!(state.entries.is_empty());
    assert_eq!(state.watches, Vec::<(std::path::PathBuf, usize)>::new());
}

#[test]
fn identities_without_parsed_summaries_remain_cacheable() {
    let root = tempfile::tempdir().unwrap();
    let directory = directory(root.path(), "tasks");
    let index = TaskIndex::new();
    let first = index
        .read(&directory, || {
            let mut note = task(&directory, 1, 0);
            note.summary = None;
            Ok(vec![note])
        })
        .unwrap();
    let second = index.read(&directory, unexpected_scan).unwrap();
    assert!(Arc::ptr_eq(&first, &second));
    assert!(second[0].summary.is_none());
    assert_eq!(second[0].id.as_ref(), "FOO-0001");
    assert_eq!(
        unique_path(&second[0]),
        Some(directory.join("FOO-0001.md").as_path())
    );
}

#[test]
fn graph_dependencies_and_diagnostics_count_toward_the_cache_budget() {
    use pwf_models::task::BlockedBy;
    use pwf_wire::task::StoredBlockedBy;

    let root = tempfile::tempdir().unwrap();
    let directory = directory(root.path(), "tasks");
    let blockers =
        BlockedBy::try_new((1..=9999).map(|number| format!("FOO-{number:04}").parse().unwrap()))
            .unwrap();
    for blocked_by in [
        StoredBlockedBy::Valid(blockers),
        StoredBlockedBy::Malformed {
            raw: "x".repeat(INDEX_BYTES_MAX),
            reason: "invalid".to_string(),
        },
    ] {
        let index = TaskIndex::new();
        let fresh = index
            .read(&directory, || {
                let mut note = task(&directory, 1, INDEX_BYTES_MAX - 64 * 1024);
                Arc::make_mut(note.graph.as_mut().unwrap()).blocked_by = blocked_by;
                Ok(vec![note])
            })
            .unwrap();
        assert_eq!(fresh.len(), 1);
        let state = index.state.lock().unwrap();
        assert!(state.entries.is_empty());
        assert_eq!(state.watches, Vec::<(std::path::PathBuf, usize)>::new());
    }
    let index = TaskIndex::new();
    let fresh = index
        .read(&directory, || {
            let mut note = task(&directory, 1, 0);
            let value = "x".repeat(INDEX_BYTES_MAX / 2);
            note.graph = Err(Arc::new(ObsidianStoreError::InvalidTaskStatus {
                path: directory.join("FOO-0001.md"),
                source: value.parse::<TaskStatus>().unwrap_err(),
                value,
            }));
            Ok(vec![note])
        })
        .unwrap();
    assert!(fresh[0].graph.is_err());
    assert!(index.state.lock().unwrap().entries.is_empty());
}

#[test]
fn events_during_scan_prevent_retention_and_force_another_scan() {
    let root = tempfile::tempdir().unwrap();
    let directory = directory(root.path(), "tasks");
    let index = TaskIndex::new();
    let scans = Cell::new(0);
    index
        .read(&directory, || {
            scans.set(scans.get() + 1);
            index.changes.lock().unwrap().observe(Ok(modified()));
            Ok(summaries(&directory, 0))
        })
        .unwrap();
    assert!(index.state.lock().unwrap().entries.is_empty());
    assert_eq!(
        index.state.lock().unwrap().watches,
        Vec::<(std::path::PathBuf, usize)>::new()
    );
    index.changes.lock().unwrap().pending_since =
        Some(Instant::now().checked_sub(DEBOUNCE).unwrap());

    index
        .read(&directory, || {
            scans.set(scans.get() + 1);
            Ok(summaries(&directory, 0))
        })
        .unwrap();
    index.read(&directory, unexpected_scan).unwrap();
    assert_eq!(scans.get(), 2);
}

#[test]
fn silent_notification_loss_is_reconciled_after_max_age() {
    let root = tempfile::tempdir().unwrap();
    let directory = directory(root.path(), "tasks");
    let index = TaskIndex::new();
    let before = index
        .read(&directory, || Ok(summaries(&directory, 0)))
        .unwrap();
    index.state.lock().unwrap().entries[0].scanned_at =
        Instant::now().checked_sub(AGE_MAX).unwrap();
    let after = index
        .read(&directory, || Ok(summaries(&directory, 0)))
        .unwrap();
    assert!(!Arc::ptr_eq(&before, &after));
}

#[test]
fn poisoned_cache_falls_back_to_fresh_metadata() {
    let root = tempfile::tempdir().unwrap();
    let directory = directory(root.path(), "tasks");
    let index = TaskIndex::new();
    let panicked = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let _ = index.read(&directory, || {
            std::panic::resume_unwind(Box::new("scan panicked"))
        });
    }));
    assert!(panicked.is_err());
    let fresh = index
        .read(&directory, || Ok(summaries(&directory, 0)))
        .unwrap();
    assert_eq!(fresh.len(), 1);
    let state = index
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(state.entries.is_empty());
    assert_eq!(state.watches, Vec::<(std::path::PathBuf, usize)>::new());
    assert!(state.watcher.is_none());
}

#[test]
fn write_churn_does_not_extend_first_observed_deadline() {
    let index = TaskIndex::new();
    let first = Instant::now().checked_sub(DEBOUNCE).unwrap();
    {
        let mut changes = index.changes.lock().unwrap();
        changes.observe(Ok(modified()));
        changes.pending_since = Some(first);
        for _ in 0..128 {
            changes.observe(Ok(modified()));
        }
        assert_eq!(changes.pending_since, Some(first));
        assert_eq!(changes.ready_generation, 0);
        assert!(changes.last_event.unwrap() > first);
    }
    let changes = index.current_changes().unwrap();
    assert_eq!(changes.ready_generation, 129);
    assert_eq!(index.changes.lock().unwrap().pending_since, None);
}

#[test]
fn unknown_rescan_and_overflow_bypass_debounce() {
    for event in [
        Event::new(EventKind::Any).add_path(PathBuf::from("vault/tasks/tasks.md")),
        Event::new(EventKind::Other),
        modified().set_flag(Flag::Rescan),
    ] {
        let mut changes = Changes::default();
        changes.observe(Ok(event));
        assert_eq!(changes.ready_generation, changes.generation);
        assert_eq!(changes.generation, 1);
        assert_eq!(changes.pending_since, None);
    }
    let mut changes = Changes {
        generation: u64::MAX,
        ..Changes::default()
    };
    changes.observe(Ok(modified()));
    assert!(changes.failed);
}

#[test]
fn read_snapshot_and_non_markdown_file_events_are_ignored() {
    for (kind, path) in [
        (
            EventKind::Access(AccessKind::Read),
            "vault/tasks/FOO-0001.md",
        ),
        (
            EventKind::Access(AccessKind::Open(AccessMode::Any)),
            "vault/tasks/FOO-0001.md",
        ),
        (
            EventKind::Access(AccessKind::Close(AccessMode::Read)),
            "vault/tasks/FOO-0001.md",
        ),
        (EventKind::Create(CreateKind::File), "vault/cache.db"),
        (EventKind::Remove(RemoveKind::File), "vault/service.log"),
        (
            EventKind::Modify(ModifyKind::Data(DataChange::Any)),
            "vault/cache.db-wal",
        ),
        (
            EventKind::Access(AccessKind::Close(AccessMode::Write)),
            "vault/service.log",
        ),
        (
            EventKind::Modify(ModifyKind::Name(RenameMode::From)),
            "vault/tasks/.syncthing.FOO-0001.md.tmp",
        ),
    ] {
        let event = Event::new(kind).add_path(PathBuf::from(path));
        assert_eq!(
            classify_task_file_event(&event),
            TaskFileEvent::Ignored,
            "{kind:?}: {path}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn the_task_file_watcher_reports_a_write_and_no_open() {
    let root = tempfile::tempdir().unwrap();
    let tasks = directory(root.path(), "tasks");
    let read = tasks.join("FOO-0001.md");
    fs::write(&read, "---\nid: FOO-0001\n---\n").unwrap();
    let (events, received) = std::sync::mpsc::channel();
    let mut watcher = task_file_watcher(events).unwrap();
    watcher.watch(&tasks, RecursiveMode::NonRecursive).unwrap();

    fs::read_to_string(&read).unwrap();
    fs::write(tasks.join("FOO-0002.md"), "---\nid: FOO-0002\n---\n").unwrap();

    // Events arrive in order, so the write's close follows anything the read reported.
    let written = EventKind::Access(AccessKind::Close(AccessMode::Write));
    let mut kinds = Vec::new();
    while kinds.last() != Some(&written) {
        let event = received.recv_timeout(Duration::from_secs(5)).unwrap();
        kinds.push(event.unwrap().kind);
    }
    assert!(
        !kinds
            .iter()
            .any(|kind| matches!(kind, EventKind::Access(AccessKind::Open(_)))),
        "{kinds:?}"
    );
}

#[test]
fn finished_syncthing_downloads_report_the_task_file() {
    let mut changes = Changes::default();
    changes.observe(Ok(Event::new(EventKind::Modify(ModifyKind::Name(
        RenameMode::Both,
    )))
    .add_path(PathBuf::from("vault/tasks/.syncthing.FOO-0001.md.tmp"))
    .add_path(PathBuf::from("vault/tasks/FOO-0001.md"))));
    assert_eq!(changes.generation, 1);
}

#[test]
fn dotted_directory_events_and_ambiguous_metadata_remain_relevant() {
    for kind in [
        EventKind::Create(CreateKind::Folder),
        EventKind::Remove(RemoveKind::Folder),
        EventKind::Modify(ModifyKind::Name(RenameMode::From)),
        EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any)),
    ] {
        let mut changes = Changes::default();
        changes.observe(Ok(
            Event::new(kind).add_path(PathBuf::from("vault/tasks.v2"))
        ));
        assert_eq!(changes.generation, 1, "{kind:?}");
    }
    let mut changes = Changes::default();
    changes.observe(Ok(modified().add_path(PathBuf::from("vault/cache.db"))));
    assert_eq!(changes.generation, 1);
    for kind in [
        EventKind::Create(CreateKind::Folder),
        EventKind::Remove(RemoveKind::Folder),
    ] {
        let mut changes = Changes::default();
        changes.observe(Ok(
            Event::new(kind).add_path(PathBuf::from("vault/tasks/tasks.md"))
        ));
        assert_eq!(
            changes.generation, 1,
            "directory with a snapshot filename: {kind:?}"
        );
    }
}

#[test]
fn rescan_invalidates_every_directory_and_releases_shared_roots() {
    let root = tempfile::tempdir().unwrap();
    let first = directory(root.path(), "first");
    let second = directory(root.path(), "second");
    let index = TaskIndex::new();
    let first_before = index.read(&first, || Ok(summaries(&first, 0))).unwrap();
    let second_before = index.read(&second, || Ok(summaries(&second, 0))).unwrap();
    index
        .changes
        .lock()
        .unwrap()
        .observe(Ok(modified().set_flag(Flag::Rescan)));

    let first_after = index.read(&first, || Ok(summaries(&first, 0))).unwrap();
    assert!(!Arc::ptr_eq(&first_before, &first_after));
    {
        let state = index.state.lock().unwrap();
        assert_eq!(state.entries.len(), 1);
        assert_eq!(watch_users(&state, &second), None);
        assert_eq!(watch_users(&state, root.path()), Some(1));
    }
    let second_after = index.read(&second, || Ok(summaries(&second, 0))).unwrap();
    assert!(!Arc::ptr_eq(&second_before, &second_after));
}

#[test]
fn a_task_edit_rescans_only_its_project_directory() {
    let root = tempfile::tempdir().unwrap();
    let first = directory(root.path(), "first");
    let second = directory(root.path(), "second");
    let index = TaskIndex::new();
    let first_before = index.read(&first, || Ok(summaries(&first, 0))).unwrap();
    let second_before = index.read(&second, || Ok(summaries(&second, 0))).unwrap();
    {
        let mut changes = index.changes.lock().unwrap();
        changes.observe(Ok(Event::new(EventKind::Modify(ModifyKind::Data(
            DataChange::Content,
        )))
        .add_path(first.join("FOO-0001.md"))));
        changes.pending_since = Some(Instant::now().checked_sub(DEBOUNCE).unwrap());
    }
    let second_after = index.read(&second, unexpected_scan).unwrap();
    assert!(Arc::ptr_eq(&second_before, &second_after));
    let scans = Cell::new(0);
    let first_after = index
        .read(&first, || {
            scans.set(scans.get() + 1);
            Ok(summaries(&first, 0))
        })
        .unwrap();
    assert_eq!(scans.get(), 1);
    assert!(!Arc::ptr_eq(&first_before, &first_after));
    index.read(&first, unexpected_scan).unwrap();
    index.assert_retained_usage(2, 3);
}

#[test]
fn a_replaced_ancestor_invalidates_descendant_directories_and_preserves_other_projects() {
    let root = tempfile::tempdir().unwrap();
    let ancestor = directory(root.path(), "vault");
    let first = directory(&ancestor, "tasks");
    let second = directory(root.path(), "other");
    let index = TaskIndex::new();
    let first_before = index.read(&first, || Ok(summaries(&first, 0))).unwrap();
    let second_before = index.read(&second, || Ok(summaries(&second, 0))).unwrap();
    {
        let mut changes = index.changes.lock().unwrap();
        changes.observe(Ok(Event::new(EventKind::Modify(ModifyKind::Name(
            RenameMode::From,
        )))
        .add_path(ancestor)));
        changes.pending_since = Some(Instant::now().checked_sub(DEBOUNCE).unwrap());
    }
    let second_after = index.read(&second, unexpected_scan).unwrap();
    let first_after = index.read(&first, || Ok(summaries(&first, 0))).unwrap();
    assert!(Arc::ptr_eq(&second_before, &second_after));
    assert!(!Arc::ptr_eq(&first_before, &first_after));
    index.assert_retained_usage(2, 4);
}

#[test]
fn later_pending_events_survive_an_earlier_ready_batch() {
    let root = tempfile::tempdir().unwrap();
    let first = directory(root.path(), "first");
    let second = directory(root.path(), "second");
    let index = TaskIndex::new();
    index.read(&first, || Ok(summaries(&first, 0))).unwrap();
    let second_before = index.read(&second, || Ok(summaries(&second, 0))).unwrap();
    {
        let mut changes = index.changes.lock().unwrap();
        changes.observe(Ok(Event::new(EventKind::Modify(ModifyKind::Data(
            DataChange::Content,
        )))
        .add_path(first.join("FOO-0001.md"))));
        changes.pending_since = Some(Instant::now().checked_sub(DEBOUNCE).unwrap());
    }
    index.current_changes().unwrap();
    index
        .changes
        .lock()
        .unwrap()
        .observe(Ok(Event::new(EventKind::Modify(ModifyKind::Data(
            DataChange::Content,
        )))
        .add_path(second.join("FOO-0001.md"))));
    index.read(&first, || Ok(summaries(&first, 0))).unwrap();
    let second_pending = index.read(&second, unexpected_scan).unwrap();
    assert!(Arc::ptr_eq(&second_before, &second_pending));
    index.changes.lock().unwrap().pending_since =
        Some(Instant::now().checked_sub(DEBOUNCE).unwrap());
    let second_after = index.read(&second, || Ok(summaries(&second, 0))).unwrap();
    assert!(!Arc::ptr_eq(&second_before, &second_after));
}

#[test]
fn excess_event_paths_fall_back_to_an_immediate_global_rescan() {
    let mut changes = Changes::default();
    for _ in 0..=CHANGE_PATH_COUNT_MAX {
        changes.observe(Ok(modified()));
    }
    assert_eq!(changes.global_generation, changes.generation);
    assert_eq!(changes.ready_generation, changes.generation);
    assert_eq!(changes.pending_since, None);
    assert!(changes.paths.is_empty());
    assert_eq!(changes.path_bytes, 0);

    changes.observe(Ok(Event::new(EventKind::Create(CreateKind::File))
        .add_path(PathBuf::from(format!(
            "/tasks/{}.md",
            "x".repeat(CHANGE_PATH_BYTES_MAX)
        )))));
    assert_eq!(changes.global_generation, changes.generation);
    assert_eq!(changes.ready_generation, changes.generation);
    assert!(changes.paths.is_empty());
    assert_eq!(changes.path_bytes, 0);
}

#[cfg(unix)]
#[test]
fn canonical_events_refresh_an_alias_without_rewriting_its_locations() {
    let root = tempfile::tempdir().unwrap();
    let canonical = directory(root.path(), "canonical").canonicalize().unwrap();
    let alias = root.path().join("alias");
    std::os::unix::fs::symlink(&canonical, &alias).unwrap();
    let index = TaskIndex::new();
    let before = index.read(&alias, || Ok(summaries(&alias, 0))).unwrap();
    {
        let mut changes = index.changes.lock().unwrap();
        changes.observe(Ok(Event::new(EventKind::Modify(ModifyKind::Data(
            DataChange::Content,
        )))
        .add_path(canonical.join("FOO-0001.md"))));
        changes.pending_since = Some(Instant::now().checked_sub(DEBOUNCE).unwrap());
    }
    let scans = Cell::new(0);
    let after = index
        .read(&alias, || {
            scans.set(scans.get() + 1);
            Ok(summaries(&alias, 0))
        })
        .unwrap();
    assert_eq!(scans.get(), 1);
    assert!(!Arc::ptr_eq(&before, &after));
    assert_eq!(
        unique_path(&after[0]),
        Some(alias.join("FOO-0001.md").as_path())
    );
    assert_eq!(
        after[0].summary.as_ref().unwrap().locator.as_path(),
        alias.join("FOO-0001.md")
    );
}

#[cfg(unix)]
#[test]
fn canonical_and_alias_entries_observe_real_writes_and_share_watch_lifetimes() {
    let root = tempfile::tempdir().unwrap();
    let canonical = directory(root.path(), "canonical").canonicalize().unwrap();
    let alias = root.path().join("alias");
    std::os::unix::fs::symlink(&canonical, &alias).unwrap();
    fs::write(canonical.join("FOO-0001.md"), "before").unwrap();
    let read = |directory: &Path| {
        let mut files = summaries(directory, 0);
        files[0].summary.as_mut().unwrap().title =
            fs::read_to_string(directory.join("FOO-0001.md")).unwrap();
        Ok(files)
    };
    let index = TaskIndex::new();
    index.read(&canonical, || read(&canonical)).unwrap();
    index.read(&alias, || read(&alias)).unwrap();
    let generation = index.changes.lock().unwrap().generation;
    fs::write(canonical.join("FOO-0001.md"), "after").unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while index.changes.lock().unwrap().generation == generation && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(index.changes.lock().unwrap().generation > generation);
    std::thread::sleep(DEBOUNCE);
    let canonical_after = index.read(&canonical, || read(&canonical)).unwrap();
    let alias_after = index.read(&alias, || read(&alias)).unwrap();
    for after in [&canonical_after, &alias_after] {
        assert_eq!(after[0].summary.as_ref().unwrap().title, "after");
    }
    assert_eq!(
        unique_path(&alias_after[0]),
        Some(alias.join("FOO-0001.md").as_path())
    );
    {
        let mut state = index.state.lock().unwrap();
        assert_eq!(state.watches.len(), 2);
        assert_eq!(watch_users(&state, &canonical), Some(2));
        let position = entry_position(&state.entries, &alias).unwrap();
        state.remove(position);
        assert_eq!(watch_users(&state, &canonical), Some(1));
        assert_eq!(state.watches.len(), 2);
    }
    let warm = index.read(&canonical, unexpected_scan).unwrap();
    assert!(Arc::ptr_eq(&canonical_after, &warm));
    index.invalidate(&canonical);
    index.assert_retained_usage(0, 0);
}

#[cfg(unix)]
#[test]
fn own_invalidation_releases_all_alias_entries_and_preserves_unrelated_projects() {
    let root = tempfile::tempdir().unwrap();
    let canonical = directory(root.path(), "canonical").canonicalize().unwrap();
    let alias = root.path().join("alias");
    let other = directory(root.path(), "other");
    std::os::unix::fs::symlink(&canonical, &alias).unwrap();
    let index = TaskIndex::new();
    index
        .read(&canonical, || Ok(summaries(&canonical, 0)))
        .unwrap();
    index.read(&alias, || Ok(summaries(&alias, 0))).unwrap();
    let before = index.read(&other, || Ok(summaries(&other, 0))).unwrap();
    fs::remove_file(&alias).unwrap();
    index.invalidate(&alias);
    assert!(
        index
            .state
            .lock()
            .unwrap()
            .entries
            .iter()
            .all(|entry| entry.directory == other)
    );
    let after = index.read(&other, unexpected_scan).unwrap();
    assert!(Arc::ptr_eq(&before, &after));
    index.assert_retained_usage(1, 2);
    std::os::unix::fs::symlink(&canonical, &alias).unwrap();
    index
        .read(&canonical, || Ok(summaries(&canonical, 0)))
        .unwrap();
    index.invalidate(&alias);
    index.assert_retained_usage(1, 2);
}

#[cfg(unix)]
#[test]
fn canonical_parent_events_refresh_a_symlink_entry_under_an_aliased_parent() {
    let root = tempfile::tempdir().unwrap();
    let parent = directory(root.path(), "parent").canonicalize().unwrap();
    let parent_alias = root.path().join("parent-alias");
    let first = directory(root.path(), "first").canonicalize().unwrap();
    let second = directory(root.path(), "second").canonicalize().unwrap();
    std::os::unix::fs::symlink(&parent, &parent_alias).unwrap();
    std::os::unix::fs::symlink(&first, parent.join("tasks")).unwrap();
    let original = parent_alias.join("tasks");
    let index = TaskIndex::new();
    let before = index
        .read(&original, || Ok(summaries(&original, 0)))
        .unwrap();
    fs::remove_file(parent.join("tasks")).unwrap();
    std::os::unix::fs::symlink(&second, parent.join("tasks")).unwrap();
    {
        let mut changes = index.changes.lock().unwrap();
        changes.observe(Ok(Event::new(EventKind::Modify(ModifyKind::Name(
            RenameMode::Both,
        )))
        .add_path(parent.join("tasks"))));
        changes.pending_since = Some(Instant::now().checked_sub(DEBOUNCE).unwrap());
    }
    let after = index
        .read(&original, || Ok(summaries(&original, 0)))
        .unwrap();
    assert!(!Arc::ptr_eq(&before, &after));
    assert_eq!(
        unique_path(&after[0]),
        Some(original.join("FOO-0001.md").as_path())
    );
    let state = index.state.lock().unwrap();
    assert_eq!(state.entries[0].watch_paths.directory.as_ref(), second);
    assert_eq!(watch_users(&state, &first), None);
    assert_eq!(watch_users(&state, &second), Some(1));
}

#[cfg(unix)]
#[test]
fn a_canonical_snapshot_name_can_be_an_authoritative_task_through_an_alias() {
    let root = tempfile::tempdir().unwrap();
    let canonical = directory(root.path(), "canonical").canonicalize().unwrap();
    let alias = root.path().join("alias");
    std::os::unix::fs::symlink(&canonical, &alias).unwrap();
    let path = canonical.join("canonical.md");
    fs::write(
        &path,
        "---\nid: FOO-0001\ntitle: before\nstatus: active\n---\n",
    )
    .unwrap();
    let read = || {
        let mut files = summaries(&alias, 0);
        let summary = files[0].summary.as_mut().unwrap();
        summary.title = crate::obsidian::MarkdownFile::read_frontmatter::<
            std::collections::BTreeMap<String, String>,
        >(&path)
        .unwrap()
        .unwrap()["title"]
            .clone();
        summary.locator = pwf_wire::task::TaskFilePath::new(alias.join("canonical.md"));
        files[0].location = TaskFileLocation::Unique(alias.join("canonical.md"));
        Ok(files)
    };
    let index = TaskIndex::new();
    let canonical_before = index.read(&canonical, || Ok(Vec::new())).unwrap();
    let before = index.read(&alias, read).unwrap();
    fs::write(
        &path,
        "---\nid: FOO-0001\ntitle: after\nstatus: active\n---\n",
    )
    .unwrap();
    {
        let mut changes = index.changes.lock().unwrap();
        changes.observe(Ok(Event::new(EventKind::Modify(ModifyKind::Data(
            DataChange::Content,
        )))
        .add_path(path.clone())));
        changes.pending_since = Some(Instant::now().checked_sub(DEBOUNCE).unwrap());
    }
    let after = index.read(&alias, read).unwrap();
    assert_eq!(after[0].summary.as_ref().unwrap().title, "after");
    assert!(!Arc::ptr_eq(&before, &after));
    assert_eq!(
        unique_path(&after[0]),
        Some(alias.join("canonical.md").as_path())
    );
    let canonical_after = index.read(&canonical, unexpected_scan).unwrap();
    assert!(Arc::ptr_eq(&canonical_before, &canonical_after));
}

#[cfg(unix)]
#[test]
fn source_snapshot_events_and_atomic_renames_preserve_alias_and_unrelated_entries() {
    let root = tempfile::tempdir().unwrap();
    let canonical = directory(root.path(), "canonical").canonicalize().unwrap();
    let alias = root.path().join("alias");
    let other = directory(root.path(), "other");
    std::os::unix::fs::symlink(&canonical, &alias).unwrap();
    let index = TaskIndex::new();
    let alias_before = index.read(&alias, || Ok(summaries(&alias, 0))).unwrap();
    let other_before = index.read(&other, || Ok(summaries(&other, 0))).unwrap();
    for name in ["alias.md", "alias.backup.md"] {
        for kind in [
            EventKind::Modify(ModifyKind::Data(DataChange::Content)),
            EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any)),
        ] {
            index
                .changes
                .lock()
                .unwrap()
                .observe(Ok(Event::new(kind).add_path(canonical.join(name))));
        }
        index
            .changes
            .lock()
            .unwrap()
            .observe(Ok(Event::new(EventKind::Modify(ModifyKind::Name(
                RenameMode::Both,
            )))
            .add_path(canonical.join(".atomic-write.tmp"))
            .add_path(canonical.join(name))));
    }
    index.changes.lock().unwrap().pending_since =
        Some(Instant::now().checked_sub(DEBOUNCE).unwrap());
    let alias_after = index.read(&alias, unexpected_scan).unwrap();
    let other_after = index.read(&other, unexpected_scan).unwrap();
    assert!(Arc::ptr_eq(&alias_before, &alias_after));
    assert!(Arc::ptr_eq(&other_before, &other_after));
}

#[test]
fn renaming_a_snapshot_named_directory_invalidates_it_and_its_descendants() {
    let root = tempfile::tempdir().unwrap();
    let parent = directory(root.path(), "tasks");
    let selected = directory(&parent, "tasks.md");
    let child = directory(&selected, "child");
    let other = directory(root.path(), "other");
    let index = TaskIndex::new();
    let before = index
        .read(&selected, || Ok(summaries(&selected, 0)))
        .unwrap();
    let child_before = index.read(&child, || Ok(summaries(&child, 0))).unwrap();
    let other_before = index.read(&other, || Ok(summaries(&other, 0))).unwrap();
    {
        let mut changes = index.changes.lock().unwrap();
        changes.observe(Ok(Event::new(EventKind::Modify(ModifyKind::Name(
            RenameMode::From,
        )))
        .add_path(selected.clone())));
        changes.pending_since = Some(Instant::now().checked_sub(DEBOUNCE).unwrap());
    }
    let after = index
        .read(&selected, || Ok(summaries(&selected, 0)))
        .unwrap();
    let child_after = index.read(&child, || Ok(summaries(&child, 0))).unwrap();
    let other_after = index.read(&other, unexpected_scan).unwrap();
    assert!(!Arc::ptr_eq(&before, &after));
    assert!(!Arc::ptr_eq(&child_before, &child_after));
    assert!(Arc::ptr_eq(&other_before, &other_after));
}

#[cfg(unix)]
#[test]
fn own_writes_through_a_retargeted_alias_invalidate_both_physical_cohorts() {
    let root = tempfile::tempdir().unwrap();
    let first = directory(root.path(), "first");
    let second = directory(root.path(), "second");
    let other = directory(root.path(), "other");
    let alias = root.path().join("alias");
    std::os::unix::fs::symlink(&first, &alias).unwrap();
    fs::write(second.join("FOO-0001.md"), "before").unwrap();
    let read_second = || {
        let mut files = summaries(&second, 0);
        files[0].summary.as_mut().unwrap().title =
            fs::read_to_string(second.join("FOO-0001.md")).unwrap();
        Ok(files)
    };
    let index = TaskIndex::new();
    index.read(&first, || Ok(summaries(&first, 0))).unwrap();
    index.read(&second, read_second).unwrap();
    index.read(&alias, || Ok(summaries(&alias, 0))).unwrap();
    let other_before = index.read(&other, || Ok(summaries(&other, 0))).unwrap();
    fs::remove_file(&alias).unwrap();
    std::os::unix::fs::symlink(&second, &alias).unwrap();
    fs::write(alias.join("FOO-0001.md"), "after").unwrap();
    index.invalidate(&alias);
    assert!(
        index
            .state
            .lock()
            .unwrap()
            .entries
            .iter()
            .all(|entry| entry.directory == other)
    );
    let after = index.read(&second, read_second).unwrap();
    assert_eq!(after[0].summary.as_ref().unwrap().title, "after");
    let other_after = index.read(&other, unexpected_scan).unwrap();
    assert!(Arc::ptr_eq(&other_before, &other_after));
    index.assert_retained_usage(2, 3);
}
