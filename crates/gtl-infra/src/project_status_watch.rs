mod planning;

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};
use planning::{Plan, index_coverage_missing, plan_with_registration};

use crate::git_client::metadata_stamp::RepositoryMetadataStamp;

const WATCHES_MAX: usize = 16 * 1024;
const PLAN_BYTES_MAX: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Default)]
struct Change {
    first: Option<Instant>,
    last: Option<Instant>,
    replan: bool,
    immediate: bool,
    generation: u64,
}

impl Change {
    const fn pending(self) -> bool {
        self.immediate || self.replan || self.first.is_some()
    }

    fn due_at(self, now: Instant) -> Option<Instant> {
        if self.immediate {
            return Some(now);
        }
        [
            self.first.map(|first| first + Duration::from_secs(5)),
            self.last.map(|last| last + Duration::from_secs(1)),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn due(self, now: Instant) -> bool {
        self.due_at(now).is_some_and(|due_at| now >= due_at)
    }
}

/// Called from the watcher's event thread, so it must not block.
pub type ProjectStatusWatchWake = Arc<dyn Fn() + Send + Sync>;

pub struct ProjectStatusWatch {
    watcher: Option<RecommendedWatcher>,
    wake: ProjectStatusWatchWake,
    plans: Arc<Mutex<Vec<Plan>>>,
    changes: Arc<Mutex<Vec<Change>>>,
    failed: Arc<AtomicBool>,
    registered: BTreeSet<PathBuf>,
    native: Vec<bool>,
    observed_native: Vec<Arc<AtomicBool>>,
    configuration: Vec<Option<RepositoryMetadataStamp>>,
    index_stamps: Mutex<Vec<Vec<RepositoryMetadataStamp>>>,
}

/// Read-only freshness state that remains invalid after its watch is detached or replaced.
#[derive(Clone)]
pub struct ProjectStatusWatchObserver {
    native: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
    changes: Arc<Mutex<Vec<Change>>>,
    project: usize,
    generation: u64,
    configuration: Option<RepositoryMetadataStamp>,
    index: Option<RepositoryMetadataStamp>,
}

impl ProjectStatusWatchObserver {
    #[must_use]
    pub fn is_current(&self) -> bool {
        self.native.load(Ordering::Acquire)
            && self
                .index
                .as_ref()
                .is_none_or(RepositoryMetadataStamp::is_current)
            && self
                .configuration
                .as_ref()
                .is_none_or(RepositoryMetadataStamp::is_current)
            && !self.failed.load(Ordering::Relaxed)
            && self
                .changes
                .lock()
                .ok()
                .and_then(|changes| changes.get(self.project).copied())
                .is_some_and(|change| !change.pending() && change.generation == self.generation)
            && self.native.load(Ordering::Acquire)
            && !self.failed.load(Ordering::Relaxed)
    }
}

impl ProjectStatusWatch {
    #[must_use]
    pub fn new(projects: usize) -> Self {
        Self::with_wake(projects, Arc::new(|| {}))
    }

    /// Calls `wake` whenever a project with nothing pending gains a change, the only moment its
    /// [`Self::change_due_at`] can move earlier.
    #[must_use]
    pub fn with_wake(projects: usize, wake: ProjectStatusWatchWake) -> Self {
        let plans = Arc::new(Mutex::new(
            (0..projects).map(|_| Plan::default()).collect::<Vec<_>>(),
        ));
        let changes = Arc::new(Mutex::new(vec![Change::default(); projects]));
        let failed = Arc::new(AtomicBool::new(false));
        let event_plans = plans.clone();
        let event_changes = changes.clone();
        let event_failed = failed.clone();
        let event_wake = wake.clone();
        let watcher = RecommendedWatcher::new(
            move |event| {
                if ignored_access(&event) {
                    return;
                }
                let Ok(mut changes) = event_changes.lock() else {
                    return;
                };
                let Ok(plans) = event_plans.lock() else {
                    return;
                };
                if record_event(event, &plans, &mut changes, &event_failed) {
                    event_wake();
                }
            },
            Config::default().with_follow_symlinks(false),
        )
        .ok();
        Self {
            watcher,
            wake,
            plans,
            changes,
            failed,
            registered: BTreeSet::new(),
            native: vec![false; projects],
            configuration: vec![None; projects],
            index_stamps: Mutex::new(vec![Vec::new(); projects]),
            observed_native: (0..projects)
                .map(|_| Arc::new(AtomicBool::new(false)))
                .collect(),
        }
    }

    #[must_use]
    pub fn interval(&self, project: usize) -> Duration {
        Duration::from_secs(if self.is_native(project) { 60 } else { 30 })
    }

    /// Grows the watch to hold at least `projects` slots.
    pub fn resize(&mut self, projects: usize) {
        if projects <= self.native.len() {
            return;
        }
        if let Ok(mut plans) = self.plans.lock() {
            plans.resize_with(projects, Plan::default);
        }
        if let Ok(mut changes) = self.changes.lock() {
            changes.resize(projects, Change::default());
        }
        self.native.resize(projects, false);
        self.configuration.resize(projects, None);
        if let Ok(stamps) = self.index_stamps.get_mut() {
            stamps.resize_with(projects, Vec::new);
        }
        self.observed_native
            .resize_with(projects, || Arc::new(AtomicBool::new(false)));
    }

    #[must_use]
    pub fn slots(&self) -> usize {
        self.native.len()
    }

    /// Capture before clearing events and reading status; later events permanently invalidate it.
    #[must_use]
    pub fn observer(&self, project: usize) -> ProjectStatusWatchObserver {
        ProjectStatusWatchObserver {
            native: self.observed_native[project].clone(),
            failed: self.failed.clone(),
            changes: self.changes.clone(),
            project,
            configuration: self.configuration[project].clone(),
            index: self.plans.lock().ok().map(|plans| {
                RepositoryMetadataStamp::from_paths(plans[project].indexes.iter().cloned())
            }),
            generation: self
                .changes
                .lock()
                .ok()
                .and_then(|changes| changes.get(project).map(|change| change.generation))
                .unwrap_or_default(),
        }
    }

    fn set_native(&mut self, project: usize, native: bool) {
        self.native[project] = native;
        self.observed_native[project].store(native, Ordering::Release);
    }

    /// Whether filesystem events reach `project`.
    #[must_use]
    pub fn is_native(&self, project: usize) -> bool {
        self.native[project] && !self.failed.load(Ordering::Relaxed)
    }

    /// Whether events or changed configuration require a fresh read, regardless of debouncing.
    #[must_use]
    pub fn pending(&self, project: usize) -> bool {
        self.configuration_stale(project)
            || self.index_stale(project)
            || self
                .changes
                .lock()
                .ok()
                .and_then(|changes| changes.get(project).copied())
                .is_none_or(Change::pending)
    }

    #[must_use]
    pub fn changed(&self, project: usize, now: Instant) -> bool {
        self.changes
            .lock()
            .ok()
            .and_then(|changes| changes.get(project).copied())
            .is_some_and(|change| change.due(now))
    }

    /// When `project`'s recorded events finish debouncing and [`Self::changed`] turns true.
    #[must_use]
    pub fn change_due_at(&self, project: usize, now: Instant) -> Option<Instant> {
        self.changes
            .lock()
            .ok()
            .and_then(|changes| changes.get(project).copied())
            .and_then(|change| change.due_at(now))
    }

    fn configuration_stale(&self, project: usize) -> bool {
        self.configuration[project]
            .as_ref()
            .is_some_and(|stamp| !stamp.is_current())
    }

    fn index_stale(&self, project: usize) -> bool {
        self.index_stamps.lock().map_or(true, |stamps| {
            stamps[project].iter().any(|stamp| !stamp.is_current())
        })
    }

    fn index_replan(&self, project: usize) -> bool {
        let Ok(mut stamps) = self.index_stamps.lock() else {
            return true;
        };
        if stamps[project]
            .iter()
            .all(RepositoryMetadataStamp::is_current)
        {
            return false;
        }
        let Ok(plans) = self.plans.lock() else {
            return true;
        };
        let plan = &plans[project];
        // Capture before inspecting the index so a concurrent replacement stays invalid.
        let stamp = RepositoryMetadataStamp::from_paths(plan.indexes.iter().cloned());
        match index_coverage_missing(plan) {
            Ok(false) => {
                stamps[project] = vec![stamp];
                false
            }
            Ok(true) | Err(_) => true,
        }
    }

    #[must_use]
    pub fn begin_check(&self, project: usize) -> bool {
        let configuration_stale = self.configuration_stale(project) || self.index_replan(project);
        self.changes.lock().map_or(true, |mut changes| {
            let change = changes[project];
            changes[project] = Change {
                generation: change.generation,
                ..Change::default()
            };
            change.replan || configuration_stale
        })
    }

    pub fn detach(&mut self, project: usize) {
        if let Ok(mut plans) = self.plans.lock() {
            plans[project] = Plan::default();
        }
        self.set_native(project, false);
        self.configuration[project] = None;
        if let Ok(stamps) = self.index_stamps.get_mut() {
            stamps[project].clear();
        }
        self.observed_native[project] = Arc::new(AtomicBool::new(false));
        self.remove_unused();
    }

    fn remove_unused(&mut self) {
        let unused = {
            let Ok(plans) = self.plans.lock() else {
                return;
            };
            self.registered
                .iter()
                .filter(|directory| {
                    !plans
                        .iter()
                        .any(|plan| plan.directories.contains(*directory))
                })
                .cloned()
                .collect::<Vec<_>>()
        };
        let Some(watcher) = self.watcher.as_mut() else {
            return;
        };
        // notify waits for its event thread, whose callback also acquires the plan lock.
        unwatch(watcher, &unused);
        for directory in unused {
            self.registered.remove(&directory);
        }
    }

    pub fn configure(&mut self, project: usize, path: &Path, cancellation: &AtomicBool) {
        if self.failed.swap(false, Ordering::Relaxed) {
            let projects = self.native.len();
            for native in &self.observed_native {
                native.store(false, Ordering::Release);
            }
            *self = Self::with_wake(projects, self.wake.clone());
            if let Ok(mut changes) = self.changes.lock() {
                changes.fill(Change {
                    replan: true,
                    immediate: true,
                    ..Change::default()
                });
            }
        }
        self.set_native(project, false);
        self.configuration[project] = Some(RepositoryMetadataStamp::configuration_for_root(path));
        let (bytes, previous_directories) = match self.plans.lock() {
            Ok(plans) => (
                plans
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| *index != project)
                    .map(|(_, plan)| plan.bytes())
                    .sum::<usize>(),
                plans[project].directories.clone(),
            ),
            Err(_) => return,
        };
        let Some(watcher) = self.watcher.as_mut() else {
            return;
        };
        let plans = &self.plans;
        let registered = &mut self.registered;
        let result = plan_with_registration(path, cancellation, &mut |coverage| {
            // Cover events before registration, then enumerate only after the watch is live.
            plans
                .lock()
                .map_err(|_| anyhow::anyhow!("watch plans lock poisoned"))?[project]
                .cover_provisionally(coverage);
            let directory = coverage.directory();
            if !registered.contains(directory) {
                anyhow::ensure!(
                    registered.len() < WATCHES_MAX,
                    "directory watch budget exceeded"
                );
                watcher.watch(directory, RecursiveMode::NonRecursive)?;
                registered.insert(directory.to_path_buf());
            }
            Ok(())
        });
        let Ok(plan) = result else {
            self.detach(project);
            return;
        };
        if bytes + plan.bytes() > PLAN_BYTES_MAX {
            self.detach(project);
            return;
        }
        let remove_unused = !previous_directories.is_subset(&plan.directories);
        let native = !plan.directories.is_empty();
        let index_stamps = plan.index_stamps.clone();
        if index_coverage_missing(&plan).unwrap_or(true) {
            self.detach(project);
            return;
        }
        if let Ok(mut plans) = self.plans.lock() {
            plans[project] = plan;
        } else {
            return;
        }
        if let Ok(stamps) = self.index_stamps.get_mut() {
            stamps[project] = index_stamps;
        }
        self.set_native(project, native);
        if remove_unused {
            self.remove_unused();
        }
    }

    #[must_use]
    pub fn registrations(&self) -> usize {
        self.registered.len()
    }
}

/// `notify` subscribes every inotify watch to open and close-after-write with no way to opt out, so
/// these are dropped on arrival. A write's `Modify` event, delivered before its close, is the
/// change.
fn ignored_access(event: &notify::Result<Event>) -> bool {
    matches!(event, Ok(event) if matches!(event.kind, EventKind::Access(_)) && !event.need_rescan())
}

/// Returns whether a project with nothing pending gained a change.
fn record_event(
    event: notify::Result<Event>,
    plans: &[Plan],
    changes: &mut [Change],
    failed: &AtomicBool,
) -> bool {
    let event = match event {
        Ok(event) if !event.need_rescan() => event,
        _ => {
            failed.store(true, Ordering::Relaxed);
            for change in changes {
                *change = Change {
                    generation: change.generation.wrapping_add(1),
                    replan: true,
                    immediate: true,
                    ..Change::default()
                };
            }
            return true;
        }
    };
    let mut newly_pending = false;
    for (plan, change) in plans.iter().zip(changes.iter_mut()) {
        if !event.paths.iter().any(|path| plan.accepts(path)) {
            continue;
        }
        newly_pending |= !change.pending();
        let now = Instant::now();
        change.generation = change.generation.wrapping_add(1);
        change.first.get_or_insert(now);
        change.last = Some(now);
        change.replan |= (matches!(
            event.kind,
            EventKind::Create(_)
                | EventKind::Remove(_)
                | EventKind::Modify(notify::event::ModifyKind::Name(_))
        ) && event
            .paths
            .iter()
            .filter(|path| plan.accepts(path))
            .any(|path| {
                matches!(
                    event.kind,
                    EventKind::Create(notify::event::CreateKind::Folder)
                        | EventKind::Remove(notify::event::RemoveKind::Folder)
                ) || !plan.status_metadata(path)
            }))
            || event.paths.iter().any(|path| plan.replans(path));
    }
    newly_pending
}

fn unwatch(watcher: &mut RecommendedWatcher, directories: &[PathBuf]) {
    for directory in directories {
        let _ = watcher.unwatch(directory);
    }
}

#[cfg(test)]
mod tests {
    use std::{fs::OpenOptions, io::Write as _};

    use notify::event::{AccessKind, AccessMode};
    use planning::WatchCoverage;

    use super::*;

    #[test]
    fn force_added_ignored_directory_replans_but_covered_index_updates_do_not() {
        let repository = crate::testing::TestRepository::new();
        repository.write(".gitignore", "/build/\n*.log\n");
        repository.write("file", "initial");
        repository.commit_all("initial");
        repository.write("build/file", "build output");
        repository.write("debug.log", "ignored log");
        let mut watch = ProjectStatusWatch::new(1);
        watch.configure(0, repository.path(), &AtomicBool::new(false));
        let build = repository.path().canonicalize().unwrap().join("build");
        assert!(!watch.plans.lock().unwrap()[0].directories.contains(&build));
        repository.write("file", "staged edit");
        repository.git(&["add", "file"]);
        assert!(watch.index_stale(0));
        assert!(!watch.index_replan(0));
        assert!(!watch.index_stale(0));
        repository.git(&["add", "-f", "build/file"]);
        assert!(watch.index_replan(0));
        watch.configure(0, repository.path(), &AtomicBool::new(false));
        assert!(watch.is_native(0));
        assert!(watch.plans.lock().unwrap()[0].directories.contains(&build));
        assert!(!watch.index_replan(0));
        let log = repository.path().canonicalize().unwrap().join("debug.log");
        assert!(!watch.plans.lock().unwrap()[0].accepts(&log));
        repository.git(&["add", "-f", "debug.log"]);
        assert!(watch.index_replan(0));
        watch.configure(0, repository.path(), &AtomicBool::new(false));
        assert!(watch.is_native(0));
        assert!(watch.plans.lock().unwrap()[0].accepts(&log));
        assert!(!watch.index_replan(0));
    }

    #[test]
    fn changed_excludes_replan_without_waiting_for_filesystem_events() {
        let temporary = tempfile::tempdir().unwrap();
        let repository = crate::testing::TestRepository::init(temporary.path().join("repository"));
        let excludes = temporary.path().join("excludes");
        std::fs::write(&excludes, "/hidden/\n").unwrap();
        repository.git(&["config", "core.excludesFile", excludes.to_str().unwrap()]);
        repository.write("hidden/file", "initial");
        let mut watch = ProjectStatusWatch::new(1);
        watch.configure(0, repository.path(), &AtomicBool::new(false));
        let hidden = repository.path().canonicalize().unwrap().join("hidden");
        assert!(!watch.plans.lock().unwrap()[0].directories.contains(&hidden));
        let observer = watch.observer(0);
        std::fs::write(&excludes, "").unwrap();
        // Configuration metadata must suffice even if no notify event has been delivered.
        assert!(watch.configuration_stale(0));
        assert!(!observer.is_current());
        assert!(watch.begin_check(0));
        watch.configure(0, repository.path(), &AtomicBool::new(false));
        assert!(watch.plans.lock().unwrap()[0].directories.contains(&hidden));
    }

    #[test]
    fn directories_created_after_enumeration_require_reconciliation() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        for name in [
            "created-after-enumeration",
            "created-after-enumeration.lock",
        ] {
            let mut provisional = Plan::default();
            provisional.cover_provisionally(&WatchCoverage::Tree(root));
            let created = root.join(name);
            std::fs::create_dir(&created).unwrap();
            let mut changes = [Change::default()];
            record_event(
                Ok(
                    Event::new(EventKind::Create(notify::event::CreateKind::Folder))
                        .add_path(created),
                ),
                &[provisional],
                &mut changes,
                &AtomicBool::new(false),
            );
            assert!(changes[0].pending(), "{name}");
            assert!(changes[0].replan, "{name}");
        }
    }

    /// What `configure` has published once every watch of `root` is live and enumeration is done.
    fn plan_during_setup(root: &Path) -> Plan {
        let mut provisional = Plan::default();
        plan_with_registration(root, &AtomicBool::new(false), &mut |coverage| {
            provisional.cover_provisionally(coverage);
            Ok(())
        })
        .unwrap();
        provisional
    }

    fn rename_event(path: PathBuf) -> Event {
        Event::new(EventKind::Modify(notify::event::ModifyKind::Name(
            notify::event::RenameMode::Any,
        )))
        .add_path(path)
    }

    fn create_folder_event(path: PathBuf) -> Event {
        Event::new(EventKind::Create(notify::event::CreateKind::Folder)).add_path(path)
    }

    #[test]
    fn events_beside_watched_paths_during_setup_do_not_mark_the_project_changed() {
        let temporary = tempfile::tempdir().unwrap();
        let parent = temporary.path().canonicalize().unwrap();
        let repository = crate::testing::TestRepository::init(parent.join("root"));
        let plan = plan_during_setup(repository.path());
        let home = directories::BaseDirs::new()
            .unwrap()
            .home_dir()
            .to_path_buf();
        for directory in [parent, home] {
            let sibling = directory.join("sibling-of-a-watched-path");
            let mut changes = [Change::default()];
            for event in [
                create_folder_event(sibling.clone()),
                Event::new(EventKind::Create(notify::event::CreateKind::File))
                    .add_path(sibling.clone()),
                Event::new(EventKind::Modify(notify::event::ModifyKind::Any))
                    .add_path(sibling.clone()),
                rename_event(sibling.clone()),
                Event::new(EventKind::Remove(notify::event::RemoveKind::File))
                    .add_path(sibling.clone()),
            ] {
                let woken = record_event(
                    Ok(event),
                    std::slice::from_ref(&plan),
                    &mut changes,
                    &AtomicBool::new(false),
                );
                assert!(!woken, "{}", sibling.display());
            }
            assert!(!changes[0].pending(), "{}", sibling.display());
            assert_eq!(changes[0].generation, 0, "{}", sibling.display());
        }
    }

    #[test]
    fn events_on_watched_paths_during_setup_still_count() {
        let temporary = tempfile::tempdir().unwrap();
        let parent = temporary.path().canonicalize().unwrap();
        let root = parent.join("root");
        let repository = crate::testing::TestRepository::init(&root);
        repository.write(".gitignore", "/target/\n");
        let plan = plan_during_setup(repository.path());
        let gitconfig = directories::BaseDirs::new()
            .unwrap()
            .home_dir()
            .join(".gitconfig");
        let replanning = [
            create_folder_event(root.clone()),
            Event::new(EventKind::Remove(notify::event::RemoveKind::Folder)).add_path(root.clone()),
            rename_event(root.clone()),
            rename_event(root.join(".git")),
            create_folder_event(root.join("new-directory")),
            // Ignore rules are only known once the plan is published.
            create_folder_event(root.join("target/new-directory")),
            Event::new(EventKind::Modify(notify::event::ModifyKind::Any)).add_path(gitconfig),
        ];
        for event in replanning {
            let paths = event.paths.clone();
            let mut changes = [Change::default()];
            record_event(
                Ok(event),
                std::slice::from_ref(&plan),
                &mut changes,
                &AtomicBool::new(false),
            );
            assert!(changes[0].pending(), "{paths:?}");
            assert!(changes[0].replan, "{paths:?}");
        }
        let mut changes = [Change::default()];
        record_event(
            Ok(
                Event::new(EventKind::Modify(notify::event::ModifyKind::Any))
                    .add_path(root.join(".git/HEAD")),
            ),
            std::slice::from_ref(&plan),
            &mut changes,
            &AtomicBool::new(false),
        );
        assert!(changes[0].pending());

        let missing = parent.join("missing");
        let plan = plan_during_setup(&missing);
        let mut changes = [Change::default()];
        record_event(
            Ok(create_folder_event(missing)),
            std::slice::from_ref(&plan),
            &mut changes,
            &AtomicBool::new(false),
        );
        assert!(changes[0].pending());
        assert!(changes[0].replan);
    }

    #[cfg(target_os = "linux")]
    fn wait_pending(watch: &ProjectStatusWatch) {
        let started = Instant::now();
        while !watch.pending(0) {
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "missing filesystem event"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn parent_watch_reports_the_root_changing_and_requires_a_replan() {
        type RootChange = fn(&Path, &Path);
        let cases: [(&str, bool, RootChange); 4] = [
            ("created", false, |root, _| {
                std::fs::create_dir(root).unwrap();
            }),
            ("removed", true, |root, _| {
                std::fs::remove_dir(root).unwrap();
            }),
            ("renamed away", true, |root, elsewhere| {
                std::fs::rename(root, elsewhere).unwrap();
            }),
            ("renamed into place", false, |root, elsewhere| {
                std::fs::create_dir(elsewhere).unwrap();
                std::fs::rename(elsewhere, root).unwrap();
            }),
        ];
        for (name, root_exists, change) in cases {
            let temporary = tempfile::tempdir().unwrap();
            let parent = temporary.path().canonicalize().unwrap();
            let root = parent.join("root");
            if root_exists {
                std::fs::create_dir(&root).unwrap();
            }
            let mut watch = ProjectStatusWatch::new(1);
            watch.configure(0, &root, &AtomicBool::new(false));
            assert!(watch.is_native(0), "{name}");
            assert!(!watch.pending(0), "{name}");
            change(&root, &parent.join("elsewhere"));
            wait_pending(&watch);
            assert!(watch.begin_check(0), "{name}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn parent_watch_counts_only_the_root_after_setup() {
        let temporary = tempfile::tempdir().unwrap();
        let parent = temporary.path().canonicalize().unwrap();
        let root = parent.join("root");
        let mut watch = ProjectStatusWatch::new(1);
        watch.configure(0, &root, &AtomicBool::new(false));
        std::fs::write(parent.join("sibling-file"), "sibling").unwrap();
        std::fs::create_dir(parent.join("sibling-directory")).unwrap();
        // inotify delivers in order, so the siblings have been judged once the root's event lands.
        std::fs::create_dir(&root).unwrap();
        wait_pending(&watch);
        assert_eq!(watch.changes.lock().unwrap()[0].generation, 1);
    }

    #[test]
    fn atomic_index_replacement_invalidates_status_without_replanning() {
        let repository = crate::testing::TestRepository::new();
        let plan = planning::plan(repository.path(), &AtomicBool::new(false)).unwrap();
        let mut changes = [Change::default()];
        let failed = AtomicBool::new(false);
        let event = Event::new(EventKind::Modify(notify::event::ModifyKind::Name(
            notify::event::RenameMode::Both,
        )))
        .add_path(repository.path().join(".git/index.lock"))
        .add_path(repository.path().join(".git/index"));
        record_event(Ok(event), &[plan], &mut changes, &failed);
        assert!(changes[0].pending());
        assert_eq!(changes[0].generation, 1);
        assert!(!changes[0].replan);
    }

    #[test]
    fn cleared_events_and_reused_slots_cannot_revive_old_observers() {
        let mut watch = ProjectStatusWatch::new(1);
        watch.set_native(0, true);
        let before = watch.observer(0);
        assert!(before.is_current());
        {
            let mut changes = watch.changes.lock().unwrap();
            changes[0].generation += 1;
            changes[0].immediate = true;
        }
        assert!(!before.is_current());
        assert!(!watch.begin_check(0));
        assert!(!before.is_current());
        let after = watch.observer(0);
        assert!(after.is_current());
        watch.detach(0);
        watch.set_native(0, true);
        assert!(!after.is_current());
        assert!(watch.observer(0).is_current());
    }

    #[test]
    fn watcher_failure_and_replacement_invalidate_observers_permanently() {
        let directory = tempfile::tempdir().unwrap();
        let mut watch = ProjectStatusWatch::new(1);
        watch.set_native(0, true);
        let before = watch.observer(0);
        watch.failed.store(true, Ordering::Relaxed);
        assert!(!before.is_current());
        watch.configure(0, directory.path(), &AtomicBool::new(false));
        assert!(watch.begin_check(0));
        assert!(!before.is_current());
        assert!(watch.observer(0).is_current());
    }

    #[test]
    fn sustained_events_cannot_extend_the_debounce_past_five_seconds() {
        let first = Instant::now();
        let change = Change {
            first: Some(first),
            last: Some(first + Duration::from_millis(4900)),
            ..Change::default()
        };
        assert!(!change.due(first + Duration::from_millis(4999)));
        assert!(change.due(first + Duration::from_secs(5)));
    }

    #[test]
    fn change_due_time_is_the_earlier_of_quiet_and_maximum_debounce() {
        let first = Instant::now();
        let now = first + Duration::from_secs(2);
        assert_eq!(Change::default().due_at(now), None);
        let quiet = Change {
            first: Some(first),
            last: Some(first + Duration::from_secs(2)),
            ..Change::default()
        };
        assert_eq!(quiet.due_at(now), Some(first + Duration::from_secs(3)));
        let sustained = Change {
            first: Some(first),
            last: Some(first + Duration::from_millis(4900)),
            ..Change::default()
        };
        assert_eq!(sustained.due_at(now), Some(first + Duration::from_secs(5)));
        let immediate = Change {
            immediate: true,
            ..quiet
        };
        assert_eq!(immediate.due_at(now), Some(now));
    }

    #[test]
    fn only_the_first_pending_change_and_overflow_request_a_wake() {
        let repository = crate::testing::TestRepository::new();
        let plan = planning::plan(repository.path(), &AtomicBool::new(false)).unwrap();
        let plans = [plan];
        let mut changes = [Change::default()];
        let failed = AtomicBool::new(false);
        let modified = || {
            Ok(
                Event::new(EventKind::Modify(notify::event::ModifyKind::Any))
                    .add_path(repository.path().join("file")),
            )
        };
        assert!(record_event(modified(), &plans, &mut changes, &failed));
        assert!(!record_event(modified(), &plans, &mut changes, &failed));
        changes[0] = Change::default();
        assert!(record_event(modified(), &plans, &mut changes, &failed));
        assert!(record_event(
            Err(notify::Error::generic("overflow")),
            &plans,
            &mut changes,
            &failed,
        ));
    }

    #[test]
    fn overflow_invalidates_the_whole_page_for_immediate_reconciliation() {
        let mut changes = vec![Change::default(); 3];
        let failed = AtomicBool::new(false);
        record_event(
            Err(notify::Error::generic("overflow")),
            &[],
            &mut changes,
            &failed,
        );
        assert!(failed.load(Ordering::Relaxed));
        assert!(
            changes
                .iter()
                .all(|change| change.replan && change.due(Instant::now()))
        );
    }
    #[test]
    fn access_events_do_not_wait_for_the_change_lock() {
        // A watch also covers the root's parent, so this nesting keeps other processes' events out.
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let file = root.join("file");
        std::fs::write(&file, "contents").unwrap();
        let mut watch = ProjectStatusWatch::new(1);
        watch.configure(0, &root, &AtomicBool::new(false));
        assert!(watch.is_native(0));
        let changes = watch.changes.clone();
        let held = changes.lock().unwrap();
        std::fs::read(&file).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        let (sender, receiver) = std::sync::mpsc::channel();
        // notify waits for its event thread, which a callback waiting for the lock would block.
        let worker = std::thread::spawn(move || {
            watch.detach(0);
            sender.send(()).unwrap();
        });
        let detached = receiver.recv_timeout(Duration::from_secs(2));
        drop(held);
        assert_eq!(detached, Ok(()));
        worker.join().unwrap();
    }

    #[test]
    fn only_a_data_write_counts_and_closing_it_adds_nothing() {
        let temporary = tempfile::tempdir().unwrap();
        let repository = crate::testing::TestRepository::init(temporary.path().join("repository"));
        repository.write("file", "contents");
        repository.commit_all("initial");
        let file = repository.path().join("file");
        let mut watch = ProjectStatusWatch::new(1);
        watch.configure(0, repository.path(), &AtomicBool::new(false));
        assert!(watch.is_native(0));
        std::fs::read(&file).unwrap();
        drop(OpenOptions::new().write(true).open(&file).unwrap());

        let mut writer = OpenOptions::new().write(true).open(&file).unwrap();
        writer.write_all(b"C").unwrap();
        drop(writer);

        let started = Instant::now();
        while !watch.pending(0) {
            assert!(started.elapsed() < Duration::from_secs(5), "write not seen");
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(watch.changes.lock().unwrap()[0].generation, 1);
    }

    #[test]
    fn only_rescan_free_access_events_are_ignored() {
        let access = |kind| Event::new(EventKind::Access(kind));
        let ignored = [
            access(AccessKind::Any),
            access(AccessKind::Open(AccessMode::Any)),
            access(AccessKind::Close(AccessMode::Read)),
            access(AccessKind::Close(AccessMode::Write)),
        ];
        for event in ignored {
            assert!(ignored_access(&Ok(event)));
        }
        let handled = [
            Event::new(EventKind::Modify(notify::event::ModifyKind::Any)),
            Event::new(EventKind::Create(notify::event::CreateKind::Any)),
            Event::new(EventKind::Remove(notify::event::RemoveKind::Any)),
            access(AccessKind::Any).set_flag(notify::event::Flag::Rescan),
        ];
        for event in handled {
            assert!(!ignored_access(&Ok(event)));
        }
        assert!(!ignored_access(&Err(notify::Error::generic("overflow"))));
    }

    #[test]
    fn removing_watches_releases_the_plan_lock_before_waiting_for_callbacks() {
        let directory = tempfile::tempdir().unwrap();
        let mut watch = ProjectStatusWatch::new(1);
        watch.configure(0, directory.path(), &AtomicBool::new(false));
        assert!(watch.registrations() > 0);
        let changes = watch.changes.clone();
        let blocked_callback = changes.lock().unwrap();
        std::fs::write(directory.path().join("file"), "event").unwrap();
        std::thread::sleep(Duration::from_millis(50));
        let (sender, receiver) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            watch.detach(0);
            sender.send(watch.registrations()).unwrap();
        });
        std::thread::sleep(Duration::from_millis(50));
        drop(blocked_callback);
        assert_eq!(receiver.recv_timeout(Duration::from_secs(2)).unwrap(), 0);
        worker.join().unwrap();
    }
}
