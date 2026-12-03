//! Reports which watched task directories saw task-file events.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher as _};

use super::{
    task_folder::TaskFolder,
    task_index::{
        TaskFileEvent, classify_task_file_event, task_event_paths_are_files,
        task_file_path_affects_directory, task_file_watcher,
    },
};

/// Coalesces an editor's burst of writes into one notification.
const SETTLE_DELAY: Duration = Duration::from_millis(50);
const PENDING_DIRECTORIES_MAX: usize = 1024;

#[derive(Debug, thiserror::Error)]
#[error("cannot watch task directories: {0}")]
pub struct TaskDirectoryWatchError(#[from] notify::Error);

/// Directories whose task files may have changed since the previous call.
#[derive(Debug, PartialEq, Eq)]
pub enum ChangedTaskDirectories {
    Some(BTreeSet<PathBuf>),
    /// Events were lost or unattributable; rescan every watched directory.
    All,
}

#[derive(Default)]
struct Pending {
    directories: BTreeSet<PathBuf>,
    all: bool,
}

/// Watches each registered directory non-recursively. Watches survive file replacement but not
/// directory replacement, so owners should rewatch periodically.
pub struct TaskDirectoryWatcher {
    watcher: RecommendedWatcher,
    registrations: Arc<Mutex<BTreeMap<PathBuf, PathBuf>>>,
    pending: Arc<Mutex<Pending>>,
    wake: Arc<tokio::sync::Notify>,
}

impl TaskDirectoryWatcher {
    pub fn new() -> Result<Self, TaskDirectoryWatchError> {
        let pending = Arc::new(Mutex::new(Pending::default()));
        let registrations = Arc::new(Mutex::new(BTreeMap::new()));
        let wake = Arc::new(tokio::sync::Notify::new());
        let watcher = task_file_watcher(notify_on_task_events(
            Arc::clone(&registrations),
            Arc::clone(&pending),
            Arc::clone(&wake),
        ))?;
        Ok(Self {
            watcher,
            registrations,
            pending,
            wake,
        })
    }

    /// Watches the directory and its `done/` folder when that exists; creating `done/` reports the
    /// directory, so the owner's next `watch` adds it.
    pub fn watch(&mut self, directory: &Path) -> Result<(), TaskDirectoryWatchError> {
        let canonical = std::fs::canonicalize(directory)
            .map_err(|source| notify::Error::io(source).add_path(directory.to_path_buf()))?;
        self.watcher
            .watch(&canonical, RecursiveMode::NonRecursive)?;
        let done = TaskFolder::Done.path(&canonical);
        if done.is_dir() {
            self.watcher.watch(&done, RecursiveMode::NonRecursive)?;
        }
        let unused = {
            let mut registrations = self.registrations.lock().map_err(|_| {
                notify::Error::generic("task directory registrations are unavailable")
            })?;
            let previous = registrations.insert(directory.to_path_buf(), canonical);
            previous.filter(|previous| !registrations.values().any(|path| path == previous))
        };
        if let Some(unused) = unused {
            self.unwatch_physical(&unused);
        }
        Ok(())
    }

    fn unwatch_physical(&mut self, canonical: &Path) {
        // A directory that disappeared has no watch left to remove.
        let _ = self.watcher.unwatch(&TaskFolder::Done.path(canonical));
        let _ = self.watcher.unwatch(canonical);
    }

    pub fn unwatch(&mut self, directory: &Path) {
        let unused = {
            let Ok(mut registrations) = self.registrations.lock() else {
                return;
            };
            registrations
                .remove(directory)
                .filter(|previous| !registrations.values().any(|path| path == previous))
        };
        if let Some(unused) = unused {
            self.unwatch_physical(&unused);
        }
    }

    /// Waits for task-file events, lets the burst settle, and drains what accumulated.
    ///
    /// Cancellation-safe: events left by a call dropped while settling are drained by the next.
    pub async fn changed(&self) -> ChangedTaskDirectories {
        if !self.has_pending() {
            self.wake.notified().await;
        }
        tokio::time::sleep(SETTLE_DELAY).await;
        let Ok(mut pending) = self.pending.lock() else {
            return ChangedTaskDirectories::All;
        };
        let pending = std::mem::take(&mut *pending);
        if pending.all {
            ChangedTaskDirectories::All
        } else {
            ChangedTaskDirectories::Some(pending.directories)
        }
    }
}

impl TaskDirectoryWatcher {
    fn has_pending(&self) -> bool {
        self.pending.lock().map_or(true, |pending| {
            pending.all || !pending.directories.is_empty()
        })
    }
}

fn notify_on_task_events(
    registrations: Arc<Mutex<BTreeMap<PathBuf, PathBuf>>>,
    pending: Arc<Mutex<Pending>>,
    wake: Arc<tokio::sync::Notify>,
) -> impl FnMut(notify::Result<Event>) + Send + 'static {
    move |event| {
        if record_event(&registrations, &pending, event) {
            wake.notify_one();
        }
    }
}

/// Returns whether the event needs a wake-up.
fn record_event(
    registrations: &Mutex<BTreeMap<PathBuf, PathBuf>>,
    pending: &Mutex<Pending>,
    event: notify::Result<Event>,
) -> bool {
    let changed = match event {
        Ok(event) => event_directories(registrations, &event),
        Err(_) => Some(ChangedTaskDirectories::All),
    };
    let Some(changed) = changed else {
        return false;
    };
    let Ok(mut pending) = pending.lock() else {
        return false;
    };
    match changed {
        ChangedTaskDirectories::All => {
            pending.all = true;
            pending.directories.clear();
        }
        ChangedTaskDirectories::Some(directories) => {
            pending.directories.extend(directories);
            if pending.directories.len() > PENDING_DIRECTORIES_MAX {
                pending.directories.clear();
                pending.all = true;
            }
        }
    }
    true
}

fn event_directories(
    registrations: &Mutex<BTreeMap<PathBuf, PathBuf>>,
    event: &Event,
) -> Option<ChangedTaskDirectories> {
    match classify_task_file_event(event) {
        TaskFileEvent::Ignored => None,
        TaskFileEvent::Rescan => Some(ChangedTaskDirectories::All),
        TaskFileEvent::Changed => {
            let Ok(registrations) = registrations.lock() else {
                return Some(ChangedTaskDirectories::All);
            };
            map_event_paths(event, &registrations)
        }
    }
}

fn map_event_paths(
    event: &Event,
    registrations: &BTreeMap<PathBuf, PathBuf>,
) -> Option<ChangedTaskDirectories> {
    let descendants = !task_event_paths_are_files(event.kind);
    let mut directories = BTreeSet::new();
    for path in &event.paths {
        if !registrations.iter().any(|(source, canonical)| {
            path_belongs_to_directory(path, source, canonical, descendants)
        }) {
            return Some(ChangedTaskDirectories::All);
        }
        directories.extend(
            registrations
                .iter()
                .filter(|(source, canonical)| {
                    task_file_path_affects_directory(path, source, canonical, descendants)
                })
                .map(|(source, _)| source.clone()),
        );
    }
    (!directories.is_empty()).then_some(ChangedTaskDirectories::Some(directories))
}

fn path_belongs_to_directory(
    path: &Path,
    source: &Path,
    canonical: &Path,
    descendants: bool,
) -> bool {
    [source, canonical].iter().any(|directory| {
        path == *directory
            || path.parent() == Some(*directory)
            || TaskFolder::is_done_path(directory, path)
            || (descendants && directory.starts_with(path))
    })
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, path::PathBuf, time::Duration};

    use notify::{
        Event, EventKind,
        event::{CreateKind, DataChange, ModifyKind, RenameMode},
    };

    use super::{
        ChangedTaskDirectories, SETTLE_DELAY, TaskDirectoryWatcher, map_event_paths,
        notify_on_task_events,
    };

    #[tokio::test(start_paused = true)]
    async fn events_survive_a_wait_cancelled_while_they_settle() {
        let watcher = TaskDirectoryWatcher::new().unwrap();
        watcher
            .registrations
            .lock()
            .unwrap()
            .insert(PathBuf::from("/tasks"), PathBuf::from("/tasks"));
        let mut deliver = notify_on_task_events(
            watcher.registrations.clone(),
            watcher.pending.clone(),
            watcher.wake.clone(),
        );
        deliver(Ok(Event::new(EventKind::Create(CreateKind::File))
            .add_path(PathBuf::from("/tasks/FOO-0001.md"))));

        assert!(
            tokio::time::timeout(SETTLE_DELAY / 2, watcher.changed())
                .await
                .is_err()
        );
        let changed = tokio::time::timeout(SETTLE_DELAY * 2, watcher.changed())
            .await
            .unwrap();
        assert!(
            matches!(&changed, ChangedTaskDirectories::Some(directories) if directories.contains(&PathBuf::from("/tasks"))),
            "{changed:?}"
        );
    }

    #[tokio::test]
    async fn task_file_writes_report_their_directory_and_reads_do_not() {
        let root = tempfile::tempdir().unwrap();
        let tasks = root.path().join("tasks");
        std::fs::create_dir(&tasks).unwrap();
        std::fs::write(tasks.join("FOO-0001.md"), "---\nid: FOO-0001\n---\n").unwrap();
        let mut watcher = TaskDirectoryWatcher::new().unwrap();
        watcher.watch(&tasks).unwrap();

        std::fs::read_to_string(tasks.join("FOO-0001.md")).unwrap();
        std::fs::write(tasks.join("notes.txt"), "ignored").unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(300), watcher.changed())
                .await
                .is_err()
        );

        std::fs::write(tasks.join("FOO-0002.md"), "---\nid: FOO-0002\n---\n").unwrap();
        let changed = tokio::time::timeout(Duration::from_secs(5), watcher.changed())
            .await
            .unwrap();
        assert!(
            matches!(&changed, ChangedTaskDirectories::Some(directories) if directories.contains(&tasks)),
            "{changed:?}"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn shared_physical_watches_report_every_registered_directory_spelling() {
        let root = tempfile::tempdir().unwrap();
        let canonical = root.path().join("canonical");
        let alias = root.path().join("alias");
        std::fs::create_dir(&canonical).unwrap();
        std::os::unix::fs::symlink(&canonical, &alias).unwrap();
        let mut watcher = TaskDirectoryWatcher::new().unwrap();
        watcher.watch(&canonical).unwrap();
        watcher.watch(&alias).unwrap();
        std::fs::write(canonical.join("FOO-0001.md"), "---\nid: FOO-0001\n---\n").unwrap();
        let changed = tokio::time::timeout(Duration::from_secs(2), watcher.changed())
            .await
            .unwrap();
        assert!(
            matches!(&changed, ChangedTaskDirectories::Some(directories)
            if directories.contains(&canonical) && directories.contains(&alias)),
            "{changed:?}"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn removing_one_alias_preserves_the_other_physical_watch() {
        let root = tempfile::tempdir().unwrap();
        let canonical = root.path().join("canonical");
        let alias = root.path().join("alias");
        std::fs::create_dir(&canonical).unwrap();
        std::os::unix::fs::symlink(&canonical, &alias).unwrap();
        let mut watcher = TaskDirectoryWatcher::new().unwrap();
        watcher.watch(&canonical).unwrap();
        watcher.watch(&alias).unwrap();
        watcher.unwatch(&alias);
        std::fs::write(canonical.join("FOO-0001.md"), "---\nid: FOO-0001\n---\n").unwrap();
        let changed = tokio::time::timeout(Duration::from_secs(2), watcher.changed())
            .await
            .unwrap();
        assert!(
            matches!(&changed, ChangedTaskDirectories::Some(directories)
            if directories.contains(&canonical)),
            "{changed:?}"
        );
    }

    #[test]
    fn canonical_events_use_each_original_directorys_snapshot_names() {
        let source = PathBuf::from("/vault/alias");
        let canonical = PathBuf::from("/physical/canonical");
        let registrations = BTreeMap::from([(source.clone(), canonical.clone())]);
        let modified = |name: &str| {
            Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Content)))
                .add_path(canonical.join(name))
        };
        let expected = Some(ChangedTaskDirectories::Some(
            [source.clone()].into_iter().collect(),
        ));
        assert_eq!(
            map_event_paths(&modified("canonical.md"), &registrations),
            expected
        );
        for name in ["alias.md", "alias.backup.md"] {
            assert_eq!(map_event_paths(&modified(name), &registrations), None);
            let renamed = Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::Both)))
                .add_path(canonical.join(".atomic-write.tmp"))
                .add_path(canonical.join(name));
            assert_eq!(map_event_paths(&renamed, &registrations), None);
        }
        let directory =
            Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::From))).add_path(canonical);
        assert_eq!(map_event_paths(&directory, &registrations), expected);
        let unknown = Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Content)))
            .add_path(PathBuf::from("/unregistered/FOO-0001.md"));
        assert_eq!(
            map_event_paths(&unknown, &registrations),
            Some(ChangedTaskDirectories::All)
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn retargeting_an_alias_moves_its_watch_and_unwatch_uses_the_registered_target() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("first");
        let second = root.path().join("second");
        let alias = root.path().join("alias");
        std::fs::create_dir(&first).unwrap();
        std::fs::create_dir(&second).unwrap();
        std::os::unix::fs::symlink(&first, &alias).unwrap();
        let mut watcher = TaskDirectoryWatcher::new().unwrap();
        watcher.watch(&alias).unwrap();
        std::fs::remove_file(&alias).unwrap();
        std::os::unix::fs::symlink(&second, &alias).unwrap();
        watcher.watch(&alias).unwrap();
        std::fs::write(first.join("FOO-0001.md"), "old target").unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(200), watcher.changed())
                .await
                .is_err()
        );
        std::fs::write(second.join("FOO-0001.md"), "new target").unwrap();
        let changed = tokio::time::timeout(Duration::from_secs(2), watcher.changed())
            .await
            .unwrap();
        assert!(
            matches!(&changed, ChangedTaskDirectories::Some(directories)
            if directories.contains(&alias)),
            "{changed:?}"
        );
        std::fs::remove_file(&alias).unwrap();
        watcher.unwatch(&alias);
        let error = notify::Watcher::unwatch(&mut watcher.watcher, &second.canonicalize().unwrap())
            .unwrap_err();
        assert!(matches!(error.kind, notify::ErrorKind::WatchNotFound));
    }

    #[tokio::test]
    async fn done_folder_events_report_the_task_directory() {
        let root = tempfile::tempdir().unwrap();
        let tasks = root.path().join("tasks");
        std::fs::create_dir(&tasks).unwrap();
        let mut watcher = TaskDirectoryWatcher::new().unwrap();
        watcher.watch(&tasks).unwrap();

        std::fs::create_dir(tasks.join("done")).unwrap();
        let changed = tokio::time::timeout(Duration::from_secs(5), watcher.changed())
            .await
            .unwrap();
        assert_eq!(
            changed,
            ChangedTaskDirectories::Some([tasks.clone()].into())
        );

        watcher.watch(&tasks).unwrap();
        std::fs::write(tasks.join("done/FOO-0001.md"), "---\nid: FOO-0001\n---\n").unwrap();
        let changed = tokio::time::timeout(Duration::from_secs(5), watcher.changed())
            .await
            .unwrap();
        assert_eq!(changed, ChangedTaskDirectories::Some([tasks].into()));
    }

    #[tokio::test]
    async fn rewatching_a_recreated_directory_restores_delivery() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("tasks");
        std::fs::create_dir(&directory).unwrap();
        let mut watcher = TaskDirectoryWatcher::new().unwrap();
        watcher.watch(&directory).unwrap();
        std::fs::rename(&directory, root.path().join("retired")).unwrap();
        tokio::time::timeout(Duration::from_secs(2), watcher.changed())
            .await
            .unwrap();
        std::fs::create_dir(&directory).unwrap();
        watcher.watch(&directory).unwrap();
        std::fs::write(directory.join("FOO-0001.md"), "replacement").unwrap();
        let changed = tokio::time::timeout(Duration::from_secs(2), watcher.changed())
            .await
            .unwrap();
        assert!(
            matches!(&changed, ChangedTaskDirectories::Some(directories)
            if directories.contains(&directory)),
            "{changed:?}"
        );
    }
}
