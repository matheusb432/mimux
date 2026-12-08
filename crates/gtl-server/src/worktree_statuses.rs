use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, Weak, atomic::AtomicBool, mpsc},
    time::{Duration, Instant},
};

use gtl_application::{
    ports::{GitClient as _, ProjectComparisonReader},
    projects::list_viewer_projects,
    repositories::get_worktree_statuses::{
        self, GetWorktreeStatuses, GetWorktreeStatusesError, PreparedWorktree,
        PreparedWorktreeStatuses, WorktreeCommits,
    },
};
use gtl_infra::{
    app_state::SqliteAppState,
    git_client::{
        HybridGitClient, metadata_stamp::RepositoryMetadataStamp, status_workers::StatusWorkers,
    },
    project_status_watch::{ProjectStatusWatch, ProjectStatusWatchObserver},
};
use gtl_models::{
    paths::RepositoryRoot,
    projects::catalogue::ProjectStatusFilter,
    repository::{
        status::StatusChanges,
        worktree_status::{WorktreeStatus, WorktreeStatuses},
    },
};

const GROUPS_RETAINED_MAX: usize = 4;
const WORKTREES_RETAINED_MAX: usize = 64;
const WARMUP_PROJECTS_MAX: usize = 256;
const RECONCILE_INTERVAL: Duration = Duration::from_secs(60);
const WARMUP_INTERVAL: Duration = Duration::from_secs(30);
const READ_DEADLINE: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub(crate) struct WorktreeStatusCache {
    groups: Arc<Mutex<Groups>>,
    workers: StatusWorkers,
    _shutdown: Arc<mpsc::Sender<()>>,
}

struct Groups(BTreeMap<RepositoryRoot, Group>);

struct Group {
    cache: Arc<Mutex<Cache>>,
    seen_at: Instant,
}

struct Cache {
    watch: ProjectStatusWatch,
    entries: BTreeMap<RepositoryRoot, Entry>,
    slots_free: Vec<usize>,
}

struct Entry {
    slot: usize,
    changes: Option<CachedChanges>,
    commits: Option<CachedCommits>,
}

struct CachedCommits {
    /// The worktree's commit and the tips its counts compare against.
    worktree: PreparedWorktree,
    // Inserted only when one original-parentage guard spans the entire graph read.
    commits: WorktreeCommits,
}

struct CachedChanges {
    changes: StatusChanges,
    stamp: RepositoryMetadataStamp,
    observer: ProjectStatusWatchObserver,
    checked_at: Instant,
}

impl CachedChanges {
    fn current(&self) -> bool {
        self.changes != StatusChanges::Unavailable
            && self.checked_at.elapsed() < RECONCILE_INTERVAL
            && self.observer.is_current()
            && self.stamp.is_current()
            && self.observer.is_current()
    }
}

impl WorktreeStatusCache {
    pub(crate) fn start(workers: StatusWorkers, database: SqliteAppState) -> anyhow::Result<Self> {
        let groups = Arc::new(Mutex::new(Groups(BTreeMap::new())));
        let (shutdown, stopped) = mpsc::channel();
        let weak = Arc::downgrade(&groups);
        let background_workers = workers.clone();
        std::thread::Builder::new()
            .name("gtl-worktree-status".into())
            .spawn(move || warm(&weak, &background_workers, &database, &stopped))?;
        Ok(Self {
            groups,
            workers,
            _shutdown: Arc::new(shutdown),
        })
    }

    pub(crate) fn read(
        &self,
        request: GetWorktreeStatuses,
        comparisons: &impl ProjectComparisonReader,
    ) -> Result<WorktreeStatuses, GetWorktreeStatusesError> {
        let prepared = get_worktree_statuses::prepare(request, &HybridGitClient, comparisons)?;
        read_prepared(&self.groups, &self.workers, prepared)
    }
}

fn read_prepared(
    groups: &Mutex<Groups>,
    workers: &StatusWorkers,
    prepared: PreparedWorktreeStatuses,
) -> Result<WorktreeStatuses, GetWorktreeStatusesError> {
    let group = group(groups, &prepared, true)?;
    let Some(group) = group else {
        let checks = workers.run(
            prepared.worktrees.iter().cloned().map(|worktree| {
                (worktree.path().clone(), move || {
                    get_worktree_statuses::read_status(&worktree, &HybridGitClient)
                })
            }),
            READ_DEADLINE,
        );
        let statuses = prepared
            .worktrees
            .iter()
            .zip(checks)
            .map(|(worktree, check)| check.unwrap_or_else(|_| worktree.unavailable()))
            .collect();
        return Ok(prepared.finish(statuses));
    };
    let mut cache = group
        .lock()
        .map_err(|_| anyhow::anyhow!("worktree status group lock poisoned"))?;
    cache.track(&prepared);
    let snapshots = prepared
        .worktrees
        .iter()
        .map(|worktree| cache.changes(worktree.path()))
        .collect::<Vec<_>>();
    let statuses = read_pending(&prepared, &snapshots, &mut cache, workers);
    let statuses = prepared
        .worktrees
        .iter()
        .zip(snapshots)
        .zip(statuses)
        .map(|((worktree, snapshot), status)| {
            let status = status.unwrap_or_else(|| worktree.unavailable());
            if let Some(snapshot) = snapshot.filter(|snapshot| snapshot.changes.is_none())
                && let Some(entry) = cache.entries.get_mut(worktree.path())
            {
                entry.changes = Some(CachedChanges {
                    changes: status.changes,
                    stamp: snapshot.stamp,
                    observer: snapshot.observer,
                    checked_at: Instant::now(),
                });
            }
            status
        })
        .collect();
    Ok(prepared.finish(statuses))
}

fn cached_ready_status(
    cache: &Cache,
    worktree: &PreparedWorktree,
    snapshot: Option<&Snapshot>,
    graph_stamp: Option<&RepositoryMetadataStamp>,
) -> Option<WorktreeStatus> {
    let graph_stamp = graph_stamp?;
    let snapshot = snapshot?;
    let changes = snapshot.changes?;
    let cached = cache.entries.get(worktree.path())?.commits.as_ref()?;
    if cached.worktree != *worktree
        || !graph_stamp.is_current()
        || !snapshot.observer.is_current()
        || !snapshot.stamp.is_current()
        || !snapshot.observer.is_current()
        || !graph_stamp.is_current()
    {
        return None;
    }
    Some(worktree.status(cached.commits.clone(), changes))
}

fn read_pending(
    prepared: &PreparedWorktreeStatuses,
    snapshots: &[Option<Snapshot>],
    cache: &mut Cache,
    workers: &StatusWorkers,
) -> Vec<Option<WorktreeStatus>> {
    let graph_stamp = prepared.worktrees.first().and_then(|worktree| {
        RepositoryMetadataStamp::worktree_divergence_reuse(worktree.path().as_ref())
    });
    let mut statuses = vec![None; prepared.worktrees.len()];
    let mut pending = Vec::new();
    for (index, (worktree, snapshot)) in prepared.worktrees.iter().zip(snapshots).enumerate() {
        let changes = snapshot.as_ref().and_then(|snapshot| snapshot.changes);
        if let Some(status) =
            cached_ready_status(cache, worktree, snapshot.as_ref(), graph_stamp.as_ref())
        {
            statuses[index] = Some(status);
        } else {
            pending.push((index, worktree.clone(), changes));
        }
    }
    let checks = workers.run(
        pending.iter().map(|(_, worktree, changes)| {
            let worktree = worktree.clone();
            let changes = *changes;
            (worktree.path().clone(), move || {
                let commits = get_worktree_statuses::read_commits(&worktree, &HybridGitClient);
                let changes = changes.unwrap_or_else(|| {
                    get_worktree_statuses::read_changes(worktree.path(), &HybridGitClient)
                });
                (commits, changes)
            })
        }),
        READ_DEADLINE,
    );
    for ((index, worktree, _), check) in pending.into_iter().zip(checks) {
        let Ok((commits, changes)) = check else {
            statuses[index] = Some(worktree.unavailable());
            continue;
        };
        if commits.is_complete()
            && graph_stamp
                .as_ref()
                .is_some_and(RepositoryMetadataStamp::is_current)
            && let Some(entry) = cache.entries.get_mut(worktree.path())
        {
            entry.commits = Some(CachedCommits {
                worktree: worktree.clone(),
                commits: commits.clone(),
            });
        }
        statuses[index] = Some(worktree.status(commits, changes));
    }
    statuses
}

fn group(
    groups: &Mutex<Groups>,
    prepared: &PreparedWorktreeStatuses,
    evict_idle: bool,
) -> anyhow::Result<Option<Arc<Mutex<Cache>>>> {
    let Some(primary) = prepared.worktrees.first().map(PreparedWorktree::path) else {
        return Ok(None);
    };
    let mut groups = groups
        .lock()
        .map_err(|_| anyhow::anyhow!("worktree status registry lock poisoned"))?;
    if let Some(group) = groups.0.get_mut(primary) {
        group.seen_at = Instant::now();
        return Ok(Some(group.cache.clone()));
    }
    let mut evicted = None;
    if groups.0.len() >= GROUPS_RETAINED_MAX {
        if !evict_idle {
            return Ok(None);
        }
        let oldest = groups
            .0
            .iter()
            .filter(|(_, group)| Arc::strong_count(&group.cache) == 1)
            .min_by_key(|(_, group)| group.seen_at)
            .map(|(path, _)| path.clone());
        let Some(oldest) = oldest else {
            return Ok(None);
        };
        evicted = groups.0.remove(&oldest);
    }
    let cache = Arc::new(Mutex::new(Cache {
        watch: ProjectStatusWatch::new(0),
        entries: BTreeMap::new(),
        slots_free: Vec::new(),
    }));
    groups.0.insert(
        primary.clone(),
        Group {
            cache: cache.clone(),
            seen_at: Instant::now(),
        },
    );
    drop(groups);
    drop(evicted);
    Ok(Some(cache))
}

fn warm(
    groups: &Weak<Mutex<Groups>>,
    workers: &StatusWorkers,
    database: &SqliteAppState,
    stopped: &mpsc::Receiver<()>,
) {
    loop {
        if matches!(stopped.try_recv(), Err(mpsc::TryRecvError::Disconnected)) {
            return;
        }
        if let Err(error) = warm_catalogue(groups, workers, database, stopped) {
            tracing::warn!(error = ?error, "worktree status warmup unavailable");
        }
        match stopped.recv_timeout(WARMUP_INTERVAL) {
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            _ => return,
        }
    }
}

fn warm_catalogue(
    groups: &Weak<Mutex<Groups>>,
    workers: &StatusWorkers,
    database: &SqliteAppState,
    stopped: &mpsc::Receiver<()>,
) -> anyhow::Result<()> {
    let projects = database.block_on(async {
        let catalogue = database.catalogue_projects().await?;
        list_viewer_projects::by_status(
            ProjectStatusFilter::Active,
            None,
            &catalogue,
            &mut *database.connection().await?,
        )
        .await
        .map_err(anyhow::Error::from)
    })?;
    let mut seen = BTreeSet::new();
    let mut warmed = 0;
    for project in projects.into_iter().take(WARMUP_PROJECTS_MAX) {
        if matches!(stopped.try_recv(), Err(mpsc::TryRecvError::Disconnected)) {
            break;
        }
        let Some(groups) = groups.upgrade() else {
            break;
        };
        let Ok(primary) = HybridGitClient.primary_worktree(&project.path) else {
            continue;
        };
        if !seen.insert(primary) || !HybridGitClient.may_have_linked_worktrees(&project.path) {
            continue;
        }
        let request = GetWorktreeStatuses {
            repository_path: project.path.as_ref().to_path_buf(),
        };
        let prepared = match get_worktree_statuses::prepare(request, &HybridGitClient, database) {
            Ok(prepared) if prepared.worktrees.len() > 1 => prepared,
            _ => continue,
        };
        match warm_prepared(&groups, workers, &prepared, stopped) {
            Ok(true) => warmed += 1,
            Ok(false) => {}
            Err(error) => tracing::debug!(error = ?error, "worktree status warmup read failed"),
        }
        if warmed >= GROUPS_RETAINED_MAX {
            break;
        }
    }
    Ok(())
}

fn warm_prepared(
    groups: &Mutex<Groups>,
    workers: &StatusWorkers,
    prepared: &PreparedWorktreeStatuses,
    stopped: &mpsc::Receiver<()>,
) -> anyhow::Result<bool> {
    let Some(group) = group(groups, prepared, false)? else {
        return Ok(false);
    };
    {
        let Ok(mut cache) = group.try_lock() else {
            return Ok(true);
        };
        cache.track(prepared);
    }
    let started = Instant::now();
    for worktree in &prepared.worktrees {
        if started.elapsed() >= READ_DEADLINE
            || matches!(stopped.try_recv(), Err(mpsc::TryRecvError::Disconnected))
        {
            break;
        }
        let snapshot = {
            let Ok(mut cache) = group.try_lock() else {
                break;
            };
            // A natively watched summary expires after `RECONCILE_INTERVAL`. One without a native
            // watch is never current, so every pass polls it at `WARMUP_INTERVAL`.
            cache.changes(worktree.path())
        };
        let Some(snapshot) = snapshot.filter(|snapshot| snapshot.changes.is_none()) else {
            continue;
        };
        let path = worktree.path().clone();
        // A background scan never holds the group lock while waiting on status workers.
        let checks = workers.run(
            [(path.clone(), move || {
                get_worktree_statuses::read_changes(&path, &HybridGitClient)
            })],
            READ_DEADLINE.saturating_sub(started.elapsed()),
        );
        let Some(Ok(changes)) = checks.into_iter().next() else {
            continue;
        };
        if changes == StatusChanges::Unavailable {
            continue;
        }
        let Ok(mut cache) = group.try_lock() else {
            continue;
        };
        if let Some(entry) = cache.entries.get_mut(worktree.path()) {
            entry.changes = Some(CachedChanges {
                changes,
                stamp: snapshot.stamp,
                observer: snapshot.observer,
                checked_at: Instant::now(),
            });
        }
    }
    Ok(true)
}

struct Snapshot {
    changes: Option<StatusChanges>,
    stamp: RepositoryMetadataStamp,
    observer: ProjectStatusWatchObserver,
}

impl Cache {
    fn track(&mut self, prepared: &PreparedWorktreeStatuses) {
        let wanted = prepared
            .worktrees
            .iter()
            .map(|worktree| worktree.path().clone())
            .collect::<BTreeSet<_>>();
        let removed = self
            .entries
            .iter()
            .filter(|(path, _)| !wanted.contains(*path))
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>();
        for path in removed {
            self.remove(&path);
        }
        for path in &wanted {
            if self.entries.contains_key(path) {
                continue;
            }
            if self.entries.len() >= WORKTREES_RETAINED_MAX {
                continue;
            }
            let slot = self.slots_free.pop().unwrap_or_else(|| {
                let slot = self.watch.slots();
                self.watch.resize(slot + 1);
                slot
            });
            self.watch
                .configure(slot, path.as_ref(), &AtomicBool::new(false));
            self.entries.insert(
                path.clone(),
                Entry {
                    slot,
                    changes: None,
                    commits: None,
                },
            );
        }
    }

    fn remove(&mut self, path: &RepositoryRoot) {
        if let Some(entry) = self.entries.remove(path) {
            self.watch.detach(entry.slot);
            self.slots_free.push(entry.slot);
        }
    }

    fn changes(&mut self, path: &RepositoryRoot) -> Option<Snapshot> {
        let entry = self.entries.get_mut(path)?;
        if let Some(changes) = entry.changes.as_ref().filter(|changes| changes.current()) {
            return Some(Snapshot {
                changes: Some(changes.changes),
                stamp: changes.stamp.clone(),
                observer: changes.observer.clone(),
            });
        }
        let observer = self.watch.observer(entry.slot);
        if self.watch.begin_check(entry.slot) || !self.watch.is_native(entry.slot) {
            self.watch
                .configure(entry.slot, path.as_ref(), &AtomicBool::new(false));
        }
        Some(Snapshot {
            changes: None,
            stamp: RepositoryMetadataStamp::read(path.as_ref(), []),
            observer,
        })
    }
}

#[cfg(test)]
mod tests {
    use gtl_application::{
        ports::{GitWorktree, RemoteTipsFingerprint},
        repositories::get_worktree_statuses::PreparedUpstream,
    };
    use gtl_models::{
        diffs::CommitId,
        git::{AheadBehind, BranchName, GitHead},
        projects::comparison::ComparisonRef,
        repository::{
            PathCount,
            worktree_status::{BaseDivergence, PrimaryComparison, WorktreeBase},
        },
    };

    use super::*;

    fn prepared_worktree(
        path: RepositoryRoot,
        tip: CommitId,
        commit: Option<CommitId>,
    ) -> PreparedWorktree {
        PreparedWorktree {
            worktree: GitWorktree {
                path,
                is_primary: false,
                head: commit.as_ref().map(|_| GitHead::Detached),
                commit,
            },
            base_tip: Some(tip),
            upstream: PreparedUpstream::NoUpstream {
                remote_tips: RemoteTipsFingerprint::default(),
            },
        }
    }

    fn statuses(worktree: PreparedWorktree) -> PreparedWorktreeStatuses {
        PreparedWorktreeStatuses {
            base: WorktreeBase::Comparison {
                reference: ComparisonRef::Local(BranchName::main()),
            },
            primary_comparison: PrimaryComparison::Unregistered,
            worktrees: vec![worktree],
        }
    }

    fn prepared(name: &str) -> PreparedWorktreeStatuses {
        prepared_at(
            RepositoryRoot::try_new(format!("//fixture.invalid/repositories/{name}").into())
                .unwrap(),
        )
    }

    fn prepared_at(path: RepositoryRoot) -> PreparedWorktreeStatuses {
        statuses(prepared_worktree(
            path,
            CommitId::try_new("1234567890123456789012345678901234567890").unwrap(),
            None,
        ))
    }

    struct Warmed {
        groups: Mutex<Groups>,
        workers: StatusWorkers,
        prepared: PreparedWorktreeStatuses,
        _running: mpsc::Sender<()>,
        stopped: mpsc::Receiver<()>,
    }

    impl Warmed {
        fn start(path: RepositoryRoot) -> anyhow::Result<Self> {
            let (running, stopped) = mpsc::channel();
            let warmed = Self {
                groups: Mutex::new(Groups(BTreeMap::new())),
                workers: StatusWorkers::start()?,
                prepared: prepared_at(path),
                _running: running,
                stopped,
            };
            warmed.pass()?;
            Ok(warmed)
        }

        fn pass(&self) -> anyhow::Result<()> {
            assert!(warm_prepared(
                &self.groups,
                &self.workers,
                &self.prepared,
                &self.stopped,
            )?);
            Ok(())
        }

        fn is_native(&self) -> anyhow::Result<bool> {
            let group = group(&self.groups, &self.prepared, false)?.unwrap();
            let cache = group.lock().unwrap();
            let entry = &cache.entries[self.prepared.worktrees[0].path()];
            Ok(cache.watch.is_native(entry.slot))
        }

        /// Replaces the cached value with one no read can produce, so a surviving value proves
        /// that the next pass did not read the worktree.
        fn age_cached_changes(&self, age: Duration) -> anyhow::Result<StatusChanges> {
            let marker = StatusChanges::Changed {
                tracked: PathCount::new(7),
                untracked: PathCount::new(7),
            };
            let group = group(&self.groups, &self.prepared, false)?.unwrap();
            let mut cache = group.lock().unwrap();
            let entry = cache
                .entries
                .get_mut(self.prepared.worktrees[0].path())
                .unwrap();
            let cached = entry.changes.as_mut().unwrap();
            cached.changes = marker;
            cached.checked_at = Instant::now().checked_sub(age).unwrap();
            Ok(marker)
        }

        fn cached_changes(&self) -> anyhow::Result<StatusChanges> {
            let group = group(&self.groups, &self.prepared, false)?.unwrap();
            let cache = group.lock().unwrap();
            let entry = &cache.entries[self.prepared.worktrees[0].path()];
            Ok(entry.changes.as_ref().unwrap().changes)
        }
    }

    fn read_while_worker_blocked(
        groups: &Arc<Mutex<Groups>>,
        workers: &StatusWorkers,
        prepared: PreparedWorktreeStatuses,
    ) -> anyhow::Result<WorktreeStatuses> {
        let (started, ready) = mpsc::channel();
        let (release, resume) = mpsc::channel();
        let blocker_workers = workers.clone();
        let path = prepared.worktrees[0].path().clone();
        let blocker = std::thread::spawn(move || {
            blocker_workers.run(
                [(path, move || {
                    started.send(()).unwrap();
                    resume.recv_timeout(Duration::from_secs(10)).unwrap();
                })],
                Duration::from_secs(15),
            )
        });
        ready.recv_timeout(Duration::from_secs(5))?;
        let reader_groups = groups.clone();
        let reader_workers = workers.clone();
        let (reply, completed) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            reply
                .send(read_prepared(&reader_groups, &reader_workers, prepared))
                .unwrap();
        });
        let result = completed.recv_timeout(Duration::from_secs(2));
        release.send(())?;
        reader.join().unwrap();
        blocker.join().unwrap();
        Ok(result??)
    }

    #[test]
    fn validated_divergence_bypasses_busy_workers_and_tracks_immutable_tips() -> anyhow::Result<()>
    {
        use gtl_infra::testing::TestRepository;
        use gtl_models::git::CommitCount;

        let primary = TestRepository::new();
        let base = CommitId::try_new(primary.commit_all("initial"))?;
        primary.write("tracked", "next");
        let head = CommitId::try_new(primary.commit_all("next"))?;
        let linked_directory = tempfile::tempdir()?;
        let linked = linked_directory.path().join("linked");
        primary.git(&[
            "worktree",
            "add",
            "--detach",
            linked.to_str().unwrap(),
            head.as_ref(),
        ]);
        let repository = TestRepository::open(linked);
        let request = |comparison: &CommitId, commit: &CommitId| {
            statuses(prepared_worktree(
                repository.root(),
                comparison.clone(),
                Some(commit.clone()),
            ))
        };
        let groups = Arc::new(Mutex::new(Groups(BTreeMap::new())));
        let workers = StatusWorkers::start()?;
        let first = read_prepared(&groups, &workers, request(&base, &base))?;
        assert_eq!(
            first.worktrees()[0].base,
            BaseDivergence::Counted(AheadBehind::default())
        );

        let original_guard =
            RepositoryMetadataStamp::worktree_divergence_reuse(repository.path()).unwrap();
        let unrelated_lock = primary.path().join(".git/refresh.lock");
        std::fs::write(&unrelated_lock, "unrelated")?;
        std::fs::remove_file(unrelated_lock)?;
        assert!(!original_guard.is_current());
        assert!(RepositoryMetadataStamp::worktree_divergence_reuse(repository.path()).is_some());

        let cached = read_while_worker_blocked(&groups, &workers, request(&base, &base))?;
        assert_eq!(cached.worktrees(), first.worktrees());

        let advanced_head = read_prepared(&groups, &workers, request(&base, &head))?;
        assert_eq!(
            advanced_head.worktrees()[0].base,
            BaseDivergence::Counted(AheadBehind {
                ahead: CommitCount::new(1),
                behind: CommitCount::new(0),
            })
        );
        let advanced_base = read_prepared(&groups, &workers, request(&head, &head))?;
        assert_eq!(
            advanced_base.worktrees()[0].base,
            BaseDivergence::Counted(AheadBehind::default())
        );
        std::fs::create_dir(primary.path().join(".git/refs/replace"))?;
        assert!(RepositoryMetadataStamp::worktree_divergence_reuse(repository.path()).is_none());
        let after_override = read_prepared(&groups, &workers, request(&head, &head))?;
        assert_eq!(after_override.worktrees(), advanced_base.worktrees());
        let group = group(&groups, &request(&head, &head), true)?.unwrap();
        let mut cache = group.lock().unwrap();
        let snapshot = cache.changes(&repository.root());
        assert!(
            cached_ready_status(
                &cache,
                &request(&head, &head).worktrees[0],
                snapshot.as_ref(),
                RepositoryMetadataStamp::worktree_divergence_reuse(repository.path()).as_ref(),
            )
            .is_none()
        );
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn warmup_discovers_a_worktree_added_to_a_single_worktree_project() -> anyhow::Result<()>
    {
        use gtl_infra::testing::TestRepository;

        let repository = TestRepository::new();
        repository.write("tracked", "initial");
        repository.commit_all("initial");
        let data = tempfile::tempdir()?;
        let catalogue = Arc::new(gtl_application::ports::InMemoryProjectCatalogue::default());
        let database =
            SqliteAppState::open_for_test_with_catalogue(data.path(), catalogue.clone()).await?;
        gtl_application::utils::add_git_project(
            &catalogue,
            &mut *database.connection().await?,
            gtl_application::utils::catalogue_project(
                "TST",
                "Test",
                &repository.path().to_string_lossy(),
            ),
        )
        .await;
        let groups = Arc::new(Mutex::new(Groups(BTreeMap::new())));
        let workers = StatusWorkers::start()?;
        let (_running, stopped) = mpsc::channel::<()>();

        warm_catalogue(&Arc::downgrade(&groups), &workers, &database, &stopped)?;
        assert!(groups.lock().unwrap().0.is_empty());

        let directory = tempfile::tempdir()?;
        let linked = directory.path().join("linked");
        repository.git(&[
            "worktree",
            "add",
            "-q",
            "--detach",
            linked.to_str().unwrap(),
        ]);
        warm_catalogue(&Arc::downgrade(&groups), &workers, &database, &stopped)?;

        let group = groups
            .lock()
            .unwrap()
            .0
            .values()
            .next()
            .unwrap()
            .cache
            .clone();
        let cache = group.lock().unwrap();
        assert_eq!(cache.entries.len(), 2);
        assert!(
            cache
                .entries
                .values()
                .all(|entry| entry.changes.as_ref().is_some_and(CachedChanges::current))
        );
        Ok(())
    }

    #[test]
    fn warmup_revisits_a_natively_watched_worktree_only_after_the_reconcile_interval()
    -> anyhow::Result<()> {
        let repository = gtl_infra::testing::TestRepository::new();
        repository.write("tracked", "initial");
        repository.commit_all("initial");
        let warmed = Warmed::start(repository.root())?;
        assert!(warmed.is_native()?);

        let marker = warmed.age_cached_changes(Duration::from_secs(45))?;
        warmed.pass()?;
        assert_eq!(warmed.cached_changes()?, marker);

        warmed.age_cached_changes(RECONCILE_INTERVAL)?;
        warmed.pass()?;
        assert_eq!(warmed.cached_changes()?, StatusChanges::Clean);
        Ok(())
    }

    #[test]
    fn warmup_keeps_polling_a_worktree_without_a_native_watch() -> anyhow::Result<()> {
        let repository = gtl_infra::testing::TestRepository::new();
        for directory in 0..2_100 {
            repository.write(&format!("directories/{directory}/tracked"), "initial");
        }
        repository.commit_all("initial");
        let warmed = Warmed::start(repository.root())?;
        assert!(!warmed.is_native()?);

        warmed.age_cached_changes(WARMUP_INTERVAL)?;
        warmed.pass()?;
        assert_eq!(warmed.cached_changes()?, StatusChanges::Clean);
        Ok(())
    }

    #[test]
    fn busy_groups_stay_bounded_and_other_repository_locks_are_independent() {
        let groups = Mutex::new(Groups(BTreeMap::new()));
        let retained = (0..GROUPS_RETAINED_MAX)
            .map(|index| {
                group(&groups, &prepared(&index.to_string()), true)
                    .unwrap()
                    .unwrap()
            })
            .collect::<Vec<_>>();
        let first = retained[0].lock().unwrap();
        assert!(retained[1].try_lock().is_ok());
        assert!(
            group(&groups, &prepared("overflow"), true)
                .unwrap()
                .is_none()
        );
        assert_eq!(groups.lock().unwrap().0.len(), GROUPS_RETAINED_MAX);
        drop(first);
        drop(retained);
        assert!(
            group(&groups, &prepared("background"), false)
                .unwrap()
                .is_none()
        );
        assert!(
            group(&groups, &prepared("replacement"), true)
                .unwrap()
                .is_some()
        );
        assert_eq!(groups.lock().unwrap().0.len(), GROUPS_RETAINED_MAX);
    }
}
