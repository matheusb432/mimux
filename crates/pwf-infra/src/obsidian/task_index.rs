use std::{
    collections::VecDeque,
    mem::size_of,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use notify::{
    Event, EventKind, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher as _,
    event::{AccessKind, AccessMode, CreateKind, ModifyKind, RemoveKind},
};

use super::{
    ObsidianStoreError,
    identity::{TaskFile, TaskFileLocation},
    project_snapshot_backup_path, project_snapshot_path,
    sync_artifact::is_sync_temporary,
    task_folder::TaskFolder,
};

const INDEX_BYTES_MAX: usize = 8 * 1024 * 1024;
const DIRECTORY_COUNT_MAX: usize = 128;
const WATCH_COUNT_MAX: usize = DIRECTORY_COUNT_MAX * 3;
const DEBOUNCE: Duration = Duration::from_millis(50);
const AGE_MAX: Duration = Duration::from_secs(60);
const CHANGE_PATH_COUNT_MAX: usize = WATCH_COUNT_MAX;
const CHANGE_PATH_BYTES_MAX: usize = 64 * 1024;

pub(super) struct TaskIndex {
    state: Mutex<IndexState>,
    changes: Arc<Mutex<Changes>>,
}

struct IndexState {
    entries: VecDeque<Entry>,
    watches: Vec<(PathBuf, usize)>,
    watcher: Option<RecommendedWatcher>,
    bytes: usize,
    generation: u64,
}

struct Entry {
    directory: PathBuf,
    watch_paths: WatchPaths,
    notes: Arc<[TaskFile]>,
    scanned_at: Instant,
    bytes: usize,
}

#[derive(Clone)]
struct WatchPaths {
    directory: Box<Path>,
    parent: Box<Path>,
    /// The `done/` folder when it existed at the scan; creating it later invalidates the entry.
    done: Option<Box<Path>>,
}

impl WatchPaths {
    fn new(directory: &Path, parent: &Path) -> std::io::Result<Self> {
        let directory = std::fs::canonicalize(directory)?;
        let done = TaskFolder::Done.path(&directory);
        Ok(Self {
            done: done.is_dir().then(|| done.into_boxed_path()),
            directory: directory.into_boxed_path(),
            parent: std::fs::canonicalize(parent)?.into_boxed_path(),
        })
    }

    fn allocated_bytes(&self) -> usize {
        self.directory.as_os_str().len()
            + self.parent.as_os_str().len()
            + self.done.as_ref().map_or(0, |done| done.as_os_str().len())
    }
}

struct Changes {
    generation: u64,
    ready_generation: u64,
    pending_since: Option<Instant>,
    last_event: Option<Instant>,
    failed: bool,
    global_generation: u64,
    paths: Vec<ChangedPath>,
    path_bytes: usize,
}

struct ChangedPath {
    path: Box<Path>,
    generation: u64,
    descendants: bool,
}

impl ChangedPath {
    fn affects(&self, entry: &Entry) -> bool {
        task_file_path_affects_directory(
            &self.path,
            &entry.directory,
            &entry.watch_paths.directory,
            self.descendants,
        ) || (self.path.parent() == Some(entry.watch_paths.parent.as_ref())
            && self.path.file_name() == entry.directory.file_name())
            || (self.descendants && entry.watch_paths.parent.starts_with(&self.path))
    }
}

pub(super) fn task_file_path_affects_directory(
    path: &Path,
    directory: &Path,
    canonical: &Path,
    descendants: bool,
) -> bool {
    let directories = [directory, canonical];
    if directories.iter().any(|directory| {
        path == *directory
            || (descendants && directory.starts_with(path))
            || task_folder_path_affects_done(path, directory)
    }) {
        return true;
    }
    directories
        .iter()
        .any(|directory| path.parent() == Some(*directory))
        && path.extension().is_some_and(|extension| extension == "md")
        && ![
            project_snapshot_path(directory),
            project_snapshot_backup_path(directory),
        ]
        .into_iter()
        .flatten()
        .any(|snapshot| snapshot.file_name() == path.file_name())
}

/// Creating, removing, or renaming `done/`, or a Markdown file in it.
fn task_folder_path_affects_done(path: &Path, task_directory: &Path) -> bool {
    TaskFolder::is_done_path(task_directory, path)
        && (path == TaskFolder::Done.path(task_directory)
            || path.extension().is_some_and(|extension| extension == "md"))
}

impl Default for Changes {
    fn default() -> Self {
        Self {
            generation: 0,
            ready_generation: 0,
            pending_since: None,
            last_event: None,
            failed: false,
            global_generation: 0,
            paths: Vec::with_capacity(CHANGE_PATH_COUNT_MAX),
            path_bytes: 0,
        }
    }
}

#[derive(Clone, Copy)]
struct ChangeGeneration {
    generation: u64,
    ready_generation: u64,
}

impl TaskIndex {
    pub(super) fn new() -> Self {
        let changes = Arc::new(Mutex::new(Changes::default()));
        let callback_changes = Arc::clone(&changes);
        let watcher = task_file_watcher(move |event| {
            if let Ok(mut changes) = callback_changes.lock() {
                changes.observe(event);
            }
        })
        .ok();
        Self {
            state: Mutex::new(IndexState {
                entries: VecDeque::with_capacity(DIRECTORY_COUNT_MAX),
                watches: Vec::with_capacity(WATCH_COUNT_MAX),
                watcher,
                bytes: 0,
                generation: 0,
            }),
            changes,
        }
    }

    /// Reuses metadata for at most 50 ms after the first external event in a batch.
    /// Every entry is rescanned on its first read after 60 seconds, even without events.
    /// The caller supplies a complete directory scan; returned arcs can outlive eviction.
    pub(super) fn read(
        &self,
        directory: &Path,
        scan: impl FnOnce() -> Result<Vec<TaskFile>, ObsidianStoreError>,
    ) -> Result<Arc<[TaskFile]>, ObsidianStoreError> {
        let mut state = match self.state.lock() {
            Ok(state) => state,
            Err(poisoned) => {
                poisoned.into_inner().disable();
                return scan().map(Arc::from);
            }
        };
        if self.invalidate_changed(&mut state).is_none() {
            state.disable();
            return scan().map(Arc::from);
        }
        if let Some(position) = entry_position(&state.entries, directory) {
            let entry = &state.entries[position];
            if entry.scanned_at.elapsed() < AGE_MAX {
                return Ok(Arc::clone(&entry.notes));
            }
            state.remove(position);
        }
        let Some(parent) = directory.parent() else {
            return scan().map(Arc::from);
        };
        let Ok(watch_paths) = WatchPaths::new(directory, parent) else {
            return scan().map(Arc::from);
        };
        if state.entries.len() == DIRECTORY_COUNT_MAX {
            state.remove(0);
        }
        if !state.watch(&watch_paths.parent)
            || !state.watch(&watch_paths.directory)
            || watch_paths
                .done
                .as_deref()
                .is_some_and(|done| !state.watch(done))
        {
            state.disable();
            return scan().map(Arc::from);
        }
        // Never hold Changes while watching, unwatching, dropping the watcher, or scanning.
        let Some(before) = self.current_changes() else {
            state.disable();
            return scan().map(Arc::from);
        };
        let scanned_at = Instant::now();
        let result = scan().map(Arc::<[TaskFile]>::from);
        let Some(after) = self.current_changes() else {
            state.disable();
            return result;
        };
        if before.generation == after.generation
            && let Ok(notes) = &result
            && state.retain(directory, &watch_paths, notes, scanned_at)
        {
            return result;
        }
        if let Some(done) = &watch_paths.done {
            state.unwatch(done);
        }
        state.unwatch(&watch_paths.directory);
        state.unwatch(&watch_paths.parent);
        result
    }

    /// Own writes remove their directory immediately, without the external debounce.
    pub(super) fn invalidate(&self, directory: &Path) {
        match self.state.lock() {
            Ok(mut state) => state.invalidate(directory),
            Err(poisoned) => poisoned.into_inner().disable(),
        }
    }

    fn invalidate_changed(&self, state: &mut IndexState) -> Option<()> {
        let (generation, global, paths) = {
            let mut changes = self.changes.lock().ok()?;
            let current = changes.current()?;
            if state.generation == current.ready_generation {
                return Some(());
            }
            let global = changes.global_generation > state.generation
                && changes.global_generation <= current.ready_generation;
            let paths: Vec<_> = changes
                .paths
                .extract_if(.., |path| path.generation <= current.ready_generation)
                .collect();
            changes.path_bytes -= paths
                .iter()
                .map(|path| path.path.as_os_str().len())
                .sum::<usize>();
            (current.ready_generation, global, paths)
        };
        for position in (0..state.entries.len()).rev() {
            let Some(entry) = state.entries.get(position) else {
                break;
            };
            if global || paths.iter().any(|changed| changed.affects(entry)) {
                state.remove(position);
            }
        }
        state.generation = generation;
        Some(())
    }

    fn current_changes(&self) -> Option<ChangeGeneration> {
        let mut changes = self.changes.lock().ok()?;
        changes.current()
    }
}

impl IndexState {
    fn invalidate(&mut self, directory: &Path) {
        let canonical_retained = self
            .entries
            .iter()
            .find(|entry| entry.directory == directory)
            .map(|entry| entry.watch_paths.directory.clone());
        let canonical_current = std::fs::canonicalize(directory).ok();
        for position in (0..self.entries.len()).rev() {
            let Some(entry) = self.entries.get(position) else {
                break;
            };
            if entry.directory == directory
                || canonical_retained.as_deref() == Some(entry.watch_paths.directory.as_ref())
                || canonical_current.as_deref() == Some(entry.watch_paths.directory.as_ref())
            {
                self.remove(position);
            }
        }
    }

    fn retain(
        &mut self,
        directory: &Path,
        watch_paths: &WatchPaths,
        notes: &Arc<[TaskFile]>,
        scanned_at: Instant,
    ) -> bool {
        let bytes = entry_bytes(directory, notes).saturating_add(watch_paths.allocated_bytes());
        let watches_bytes = watch_paths.allocated_bytes();
        if self
            .overhead()
            .saturating_add(watches_bytes)
            .saturating_add(bytes)
            > INDEX_BYTES_MAX
        {
            return false;
        }
        while self.accounted_bytes().saturating_add(bytes) > INDEX_BYTES_MAX
            && !self.entries.is_empty()
        {
            self.remove(0);
        }
        if self.watcher.is_none() {
            return false;
        }
        self.bytes += bytes;
        self.entries.push_back(Entry {
            directory: directory.to_path_buf(),
            watch_paths: watch_paths.clone(),
            notes: Arc::clone(notes),
            scanned_at,
            bytes,
        });
        true
    }

    fn overhead(&self) -> usize {
        // Charge Arc headers, reserved slots, and the notification queue's full path budget.
        size_of::<TaskIndex>()
            + size_of::<Mutex<Changes>>()
            + CHANGE_PATH_COUNT_MAX * size_of::<ChangedPath>()
            + CHANGE_PATH_BYTES_MAX
            + 2 * size_of::<[usize; 2]>()
            + self.entries.capacity() * size_of::<Entry>()
            + self.watches.capacity() * size_of::<(PathBuf, usize)>()
    }

    fn accounted_bytes(&self) -> usize {
        self.overhead().saturating_add(self.bytes)
    }

    fn disable(&mut self) {
        self.watcher = None;
        self.entries.clear();
        self.watches.clear();
        self.bytes = 0;
    }

    fn watch(&mut self, path: &Path) -> bool {
        if self.watcher.is_none() {
            return false;
        }
        if let Some((_, users)) = self.watches.iter_mut().find(|(watched, _)| watched == path) {
            *users += 1;
            return true;
        }
        let bytes = path.as_os_str().len();
        while self.accounted_bytes().saturating_add(bytes) > INDEX_BYTES_MAX
            && !self.entries.is_empty()
        {
            self.remove(0);
        }
        if self.watches.len() == WATCH_COUNT_MAX
            || self.accounted_bytes().saturating_add(bytes) > INDEX_BYTES_MAX
            || self
                .watcher
                .as_mut()
                .is_none_or(|watcher| watcher.watch(path, RecursiveMode::NonRecursive).is_err())
        {
            return false;
        }
        self.watches.push((path.to_path_buf(), 1));
        self.bytes += bytes;
        true
    }

    fn unwatch(&mut self, path: &Path) {
        let Some(position) = self.watches.iter().position(|(watched, _)| watched == path) else {
            return;
        };
        self.watches[position].1 -= 1;
        if self.watches[position].1 > 0 {
            return;
        }
        if !self
            .watcher
            .as_mut()
            .is_some_and(|watcher| match watcher.unwatch(path) {
                Ok(()) => true,
                Err(error) => matches!(error.kind, notify::ErrorKind::WatchNotFound),
            })
        {
            self.disable();
            return;
        }
        let (path, _) = self.watches.swap_remove(position);
        self.bytes -= path.as_os_str().len();
    }

    fn remove(&mut self, position: usize) {
        if let Some(entry) = self.entries.remove(position) {
            self.bytes -= entry.bytes;
            if let Some(done) = &entry.watch_paths.done {
                self.unwatch(done);
            }
            self.unwatch(&entry.watch_paths.directory);
            self.unwatch(&entry.watch_paths.parent);
        }
    }
}

/// A watcher that hears what [`classify_task_file_event`] acts on: entries created, removed,
/// renamed, and changed, and files closed after writing. notify's default also reports every open,
/// which would wake the watcher once for each task file a scan reads.
pub(super) fn task_file_watcher(
    handler: impl notify::EventHandler,
) -> notify::Result<RecommendedWatcher> {
    RecommendedWatcher::new(
        handler,
        notify::Config::default()
            .with_event_kinds(EventKindMask::CORE | EventKindMask::ACCESS_CLOSE),
    )
}

/// How a filesystem event affects task files in watched directories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TaskFileEvent {
    /// Reads, synchronizer downloads, and non-Markdown file events.
    Ignored,
    /// Task files in the event's paths or their directories may have changed.
    Changed,
    /// The OS dropped or could not describe events; rescan every watched directory.
    Rescan,
}

pub(super) fn classify_task_file_event(event: &Event) -> TaskFileEvent {
    if event.need_rescan()
        || event.paths.is_empty()
        || matches!(event.kind, EventKind::Any | EventKind::Other)
    {
        return TaskFileEvent::Rescan;
    }
    // Rename and metadata events can describe directories, even with a file extension.
    let files_only = task_event_paths_are_files(event.kind);
    let directories_only = matches!(
        event.kind,
        EventKind::Create(CreateKind::Folder) | EventKind::Remove(RemoveKind::Folder)
    );
    if matches!(
        event.kind,
        EventKind::Access(
            AccessKind::Read | AccessKind::Open(_) | AccessKind::Close(AccessMode::Read)
        )
    ) || event.paths.iter().all(|path| {
        (!directories_only && sync_download(path))
            || (files_only && path.extension().is_some_and(|extension| extension != "md"))
    }) {
        TaskFileEvent::Ignored
    } else {
        TaskFileEvent::Changed
    }
}

pub(super) fn task_event_paths_are_files(kind: EventKind) -> bool {
    matches!(
        kind,
        EventKind::Create(CreateKind::File)
            | EventKind::Remove(RemoveKind::File)
            | EventKind::Modify(ModifyKind::Data(_))
            | EventKind::Access(AccessKind::Close(AccessMode::Write))
    )
}

impl Changes {
    fn current(&mut self) -> Option<ChangeGeneration> {
        if self.failed {
            return None;
        }
        if self
            .pending_since
            .is_some_and(|first| first.elapsed() >= DEBOUNCE)
        {
            self.ready_generation = self.generation;
            self.pending_since = None;
        }
        Some(ChangeGeneration {
            generation: self.generation,
            ready_generation: self.ready_generation,
        })
    }

    fn observe(&mut self, result: notify::Result<Event>) {
        let Ok(event) = result else {
            self.failed = true;
            return;
        };
        let immediate = match classify_task_file_event(&event) {
            TaskFileEvent::Ignored => return,
            TaskFileEvent::Changed => false,
            TaskFileEvent::Rescan => true,
        };
        let Some(generation) = self.generation.checked_add(1) else {
            self.failed = true;
            return;
        };
        self.generation = generation;
        self.last_event = Some(Instant::now());
        let immediate = immediate || !self.record_paths(event, generation);
        if immediate {
            self.global_generation = generation;
            self.paths.clear();
            self.path_bytes = 0;
            self.ready_generation = generation;
            self.pending_since = None;
        } else {
            self.pending_since = self.pending_since.or(self.last_event);
        }
    }

    fn record_paths(&mut self, event: Event, generation: u64) -> bool {
        let descendants = !task_event_paths_are_files(event.kind);
        for path in event.paths {
            if self.paths.len() == CHANGE_PATH_COUNT_MAX
                || self.path_bytes.saturating_add(path.as_os_str().len()) > CHANGE_PATH_BYTES_MAX
            {
                return false;
            }
            self.path_bytes += path.as_os_str().len();
            self.paths.push(ChangedPath {
                path: path.into_boxed_path(),
                generation,
                descendants,
            });
        }
        true
    }
}

fn entry_bytes(directory: &Path, notes: &[TaskFile]) -> usize {
    notes.iter().fold(
        directory
            .as_os_str()
            .len()
            .saturating_add(size_of::<[usize; 2]>()),
        |bytes, note| {
            [
                size_of::<TaskFile>(),
                match &note.location {
                    TaskFileLocation::Unique(path) => path.as_os_str().len(),
                    TaskFileLocation::Duplicated(paths) => paths
                        .iter()
                        .map(|path| size_of::<PathBuf>() + path.as_os_str().len())
                        .sum(),
                },
                note.id.as_ref().len(),
                note.id.project_id().as_ref().len(),
                graph_bytes(&note.graph),
                note.summary.as_ref().map_or(0, |summary| {
                    [
                        size_of::<pwf_application::ports::task_vault::TaskSummaryRecord>(),
                        summary.id.as_ref().len(),
                        summary.id.project_id().as_ref().len(),
                        summary.title.capacity(),
                        summary.locator.as_path().as_os_str().len(),
                        summary.effort.as_ref().map_or(0, String::capacity),
                        summary.priority.as_ref().map_or(0, String::capacity),
                        summary.tags.as_ref().map_or(0, |tags| tags.as_ref().len()),
                    ]
                    .into_iter()
                    .fold(0, usize::saturating_add)
                }),
            ]
            .into_iter()
            .fold(bytes, usize::saturating_add)
        },
    )
}

fn graph_bytes(
    graph: &Result<
        Arc<pwf_application::ports::task_vault::TaskGraphRecord>,
        Arc<ObsidianStoreError>,
    >,
) -> usize {
    use pwf_wire::task::StoredBlockedBy;

    match graph {
        Ok(graph) => (size_of::<pwf_application::ports::task_vault::TaskGraphRecord>()
            + size_of::<[usize; 2]>())
        .saturating_add(graph.title.capacity())
        .saturating_add(match &graph.blocked_by {
            StoredBlockedBy::Absent => 0,
            StoredBlockedBy::Valid(blockers) => blockers.iter().fold(0_usize, |bytes, id| {
                bytes
                    .saturating_add(size_of::<pwf_models::task::TaskId>())
                    .saturating_add(id.as_ref().len())
                    .saturating_add(id.project_id().as_ref().len())
            }),
            StoredBlockedBy::Malformed { raw, reason } => {
                raw.capacity().saturating_add(reason.capacity())
            }
        }),
        Err(error) => match error.as_ref() {
            ObsidianStoreError::InvalidTaskStatus { path, value, .. } => {
                size_of::<ObsidianStoreError>()
                    + size_of::<[usize; 2]>()
                    + path.as_os_str().len()
                    + value.capacity()
                    + value.len()
            }
            // Opaque I/O errors may retain arbitrary data; return the snapshot without caching it.
            _ => usize::MAX,
        },
    }
}

fn entry_position(entries: &VecDeque<Entry>, directory: &Path) -> Option<usize> {
    entries
        .iter()
        .position(|entry| entry.directory == directory)
}

/// Syncthing renames each finished download into place, which reports the task file itself.
fn sync_download(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(is_sync_temporary)
}

#[cfg(test)]
mod tests;
