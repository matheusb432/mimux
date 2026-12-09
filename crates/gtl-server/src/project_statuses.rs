use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use gtl_application::{
    projects::{comparison, get_viewer_project_status, list_viewer_projects, status_index},
    repositories::get_repository_statuses,
};
use gtl_infra::{
    app_state::SqliteAppState,
    git_client::{
        HybridGitClient, metadata_stamp::RepositoryMetadataStamp, status_workers::StatusWorkers,
    },
    project_status_watch::{ProjectStatusWatch, ProjectStatusWatchObserver},
};
use gtl_models::{
    failure::{ErrorMeta, Failure},
    paths::{ProjectName, RepositoryRoot},
    projects::catalogue::{ProjectId, ProjectStatus, ProjectStatusFilter},
    repository::{
        status::{RepositoryStatus, StatusChanges, StatusHead, StatusResult, StatusUpstream},
        traversal::RepositoryTarget,
    },
};
use gtl_wire::viewer::projects::{ViewerProject, ViewerProjectStatus, ViewerProjectStatusUpdate};
use tokio::sync::oneshot;

pub(crate) const STATUS_DEADLINE: Duration = Duration::from_secs(30);
const REPLY_DEADLINE: Duration = Duration::from_secs(35);
const TICK_SPACING_MIN: Duration = Duration::from_millis(100);
const CATALOGUE_RECOVERY_INTERVAL: Duration = Duration::from_secs(60);
const WATCH_SETUP_BUDGET: Duration = Duration::from_millis(50);
const REQUESTS_MAX: usize = 64;

/// The latest status read of one project.
#[derive(Debug, Clone)]
pub(crate) struct ProjectStatusCheck {
    pub(crate) repository: StatusResult,
    pub(crate) viewer: Option<ViewerProjectStatus>,
}

impl ProjectStatusCheck {
    fn read(project: ViewerProject, git: HybridGitClient) -> Self {
        match get_viewer_project_status::execute(project.clone(), &git) {
            Ok(status) => Self {
                repository: status_result(project.name, &status.status),
                viewer: Some(status),
            },
            Err(error) => {
                tracing::warn!(error = ?error, project = %project.id, "project status unavailable");
                let target = RepositoryTarget {
                    label: project.name.clone(),
                    path: project.path,
                };
                Self {
                    repository: get_repository_statuses::execute(vec![target], &git)
                        .pop()
                        .unwrap_or_else(|| unavailable_result(&project.name)),
                    viewer: None,
                }
            }
        }
    }

    fn unavailable(project: &ViewerProject) -> Self {
        Self {
            repository: unavailable_result(&project.name),
            viewer: None,
        }
    }

    /// The dashboard update for this read; incomplete reads are unavailable.
    pub(crate) fn update(&self, id: &ProjectId) -> ViewerProjectStatusUpdate {
        match &self.viewer {
            Some(status)
                if !matches!(
                    status.status,
                    RepositoryStatus::Present {
                        head: StatusHead::Unavailable,
                        ..
                    } | RepositoryStatus::Present {
                        changes: StatusChanges::Unavailable,
                        ..
                    }
                ) =>
            {
                ViewerProjectStatusUpdate::Status(status.clone())
            }
            _ => ViewerProjectStatusUpdate::Unavailable(id.clone()),
        }
    }

    fn references(&self, project: &ViewerProject) -> Vec<String> {
        let upstream = match self.repository.repository() {
            RepositoryStatus::Present {
                head:
                    StatusHead::Branch {
                        upstream: StatusUpstream::Tracking { reference, .. },
                        ..
                    },
                ..
            } => Some(format!("refs/remotes/{reference}")),
            _ => None,
        };
        let mut references = Vec::new();
        for reference in upstream.into_iter().chain(comparison_references(project)) {
            if !references.contains(&reference) {
                references.push(reference);
            }
        }
        references
    }
}

/// The refs that decide what the project's comparison branch resolves to; stamping
/// `origin`'s default-branch pointer also stamps the branch it names.
fn comparison_references(project: &ViewerProject) -> Vec<String> {
    comparison::comparison_candidate_revisions(&project.comparison_branch)
        .iter()
        .map(ToString::to_string)
        .collect()
}

fn status_result(name: ProjectName, status: &RepositoryStatus) -> StatusResult {
    match status {
        RepositoryStatus::Absent => StatusResult::absent(name),
        RepositoryStatus::Present { head, changes } => {
            StatusResult::present(name, head.clone(), *changes)
        }
    }
}

fn unavailable_result(name: &ProjectName) -> StatusResult {
    StatusResult::present(
        name.clone(),
        StatusHead::Unavailable,
        StatusChanges::Unavailable,
    )
}

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub(crate) enum ProjectStatusMonitorError {
    #[error("project status monitor is busy")]
    #[meta(failure = Failure::Busy)]
    Busy,
    #[error("project status monitor stopped")]
    #[meta(private(Unavailable))]
    Stopped,
    #[error("project status read timed out")]
    #[meta(private(DeadlineExceeded))]
    TimedOut,
}

/// Keeps every active project's status warm behind filesystem watches.
#[derive(Clone)]
pub(crate) struct ProjectStatusMonitor {
    requests: Arc<mpsc::SyncSender<Request>>,
    wake: MonitorWake,
    cached: CachedStatuses,
    #[cfg(any(test, feature = "testing"))]
    observations: Observations,
}

#[derive(Clone, Default)]
struct Observations {
    checks: Arc<AtomicU64>,
    registrations: Arc<AtomicUsize>,
    ticks: Arc<AtomicU64>,
    catalogue_reads: Arc<AtomicU64>,
}

enum Request {
    Fresh {
        projects: Vec<ViewerProject>,
        reply: oneshot::Sender<Vec<ProjectStatusCheck>>,
    },
    Subscribe {
        ids: Vec<ProjectId>,
        updates: tokio::sync::mpsc::Sender<ViewerProjectStatusUpdate>,
        closed_wake_stop: oneshot::Sender<()>,
    },
    Wake,
}

/// Interrupts the monitor's wait while keeping at most one wake queued, so event bursts cannot
/// crowd out foreground requests. Holding it does not keep the monitor running.
#[derive(Clone)]
struct MonitorWake {
    requests: Weak<mpsc::SyncSender<Request>>,
    queued: Arc<AtomicBool>,
}

impl MonitorWake {
    fn new(requests: &Arc<mpsc::SyncSender<Request>>) -> Self {
        Self {
            requests: Arc::downgrade(requests),
            queued: Arc::default(),
        }
    }

    fn send(&self) {
        if self.queued.swap(true, Ordering::AcqRel) {
            return;
        }
        let sent = self
            .requests
            .upgrade()
            .is_some_and(|requests| requests.try_send(Request::Wake).is_ok());
        // A full queue wakes the monitor anyway, and it recomputes its deadline after each request.
        if !sent {
            self.queued.store(false, Ordering::Release);
        }
    }

    fn monitor_stopped(&self) -> bool {
        self.requests.strong_count() == 0
    }

    /// Call before reading whatever the wake announced, so a later change wakes again.
    fn received(&self) {
        self.queued.store(false, Ordering::Release);
    }
}

/// Marks the catalogue stale and wakes the monitor after each change to core's projects or
/// profiles, until the monitor stops.
async fn follow_catalogue_changes(
    mut changes: tokio::sync::watch::Receiver<u64>,
    catalogue_stale: Arc<AtomicBool>,
    wake: MonitorWake,
) {
    while changes.changed().await.is_ok() && !wake.monitor_stopped() {
        catalogue_stale.store(true, Ordering::Release);
        wake.send();
    }
}

impl ProjectStatusMonitor {
    pub(crate) fn start(
        git: HybridGitClient,
        workers: StatusWorkers,
        database: SqliteAppState,
    ) -> anyhow::Result<Self> {
        Self::start_with_catalogue_recovery(git, workers, database, CATALOGUE_RECOVERY_INTERVAL)
    }

    fn start_with_catalogue_recovery(
        git: HybridGitClient,
        workers: StatusWorkers,
        database: SqliteAppState,
        catalogue_recovery_interval: Duration,
    ) -> anyhow::Result<Self> {
        // The extra slot belongs to the single queued wake.
        let (requests, receiver) = mpsc::sync_channel(REQUESTS_MAX + 1);
        let requests = Arc::new(requests);
        let wake = MonitorWake::new(&requests);
        let catalogue_stale = Arc::new(AtomicBool::new(false));
        database.on_project_catalogue_write({
            let catalogue_stale = catalogue_stale.clone();
            let wake = wake.clone();
            move || {
                catalogue_stale.store(true, Ordering::Release);
                wake.send();
            }
        });
        // Core's catalogue changes on connections of its own, which the write hook never sees.
        tokio::spawn(follow_catalogue_changes(
            database.project_catalogue().subscribe_catalogue_changes(),
            catalogue_stale.clone(),
            wake.clone(),
        ));
        let observations = Observations::default();
        let cached = CachedStatuses::default();
        let monitor = Monitor {
            git,
            cached: cached.clone(),
            workers,
            database,
            observations: observations.clone(),
            watch: {
                let wake = wake.clone();
                ProjectStatusWatch::with_wake(0, Arc::new(move || wake.send()))
            },
            wake: wake.clone(),
            watch_cancellation: AtomicBool::new(false),
            catalogue: BTreeMap::new(),
            catalogue_read_at: None,
            catalogue_stale,
            catalogue_recovery_interval,
            retrack: true,
            tracked: BTreeMap::new(),
            free_slots: Vec::new(),
            entries: BTreeMap::new(),
            subscribers: Vec::new(),
        };
        std::thread::Builder::new()
            .name("gtl-project-status".into())
            .spawn(move || monitor.run(&receiver))?;
        Ok(Self {
            requests,
            wake,
            cached,
            #[cfg(any(test, feature = "testing"))]
            observations,
        })
    }

    /// Returns current statuses, reading only projects whose cached status may be stale.
    pub(crate) async fn fresh(
        &self,
        projects: Vec<ViewerProject>,
    ) -> Result<Vec<ProjectStatusCheck>, ProjectStatusMonitorError> {
        if let Some(checks) = self.cached.get_current(&projects) {
            return Ok(checks);
        }
        let (reply, response) = oneshot::channel();
        self.send(Request::Fresh { projects, reply })?;
        tokio::time::timeout(REPLY_DEADLINE, response)
            .await
            .map_err(|_| ProjectStatusMonitorError::TimedOut)?
            .map_err(|_| ProjectStatusMonitorError::Stopped)
    }

    /// Returns the current status of the project checked out at `target`'s path, labelled by
    /// `target`, or `None` when the monitor has no read of a project there.
    pub(crate) async fn fresh_at(
        &self,
        target: &RepositoryTarget,
    ) -> Result<Option<StatusResult>, ProjectStatusMonitorError> {
        let Some(project) = self.cached.project_at(&target.path) else {
            return Ok(None);
        };
        Ok(self
            .fresh(vec![project])
            .await?
            .pop()
            .map(|check| status_result(target.label.clone(), check.repository.repository())))
    }

    /// Streams status updates for `ids` until `updates` closes, starting with cached values.
    /// Spawns a task that wakes the monitor when `updates` closes, so call it inside a Tokio
    /// runtime.
    pub(crate) fn subscribe(
        &self,
        ids: Vec<ProjectId>,
        updates: tokio::sync::mpsc::Sender<ViewerProjectStatusUpdate>,
    ) -> Result<(), ProjectStatusMonitorError> {
        let watched = updates.clone();
        let (closed_wake_stop, stopped) = oneshot::channel();
        self.send(Request::Subscribe {
            ids,
            updates,
            closed_wake_stop,
        })?;
        let wake = self.wake.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = watched.closed() => wake.send(),
                _ = stopped => {}
            }
        });
        Ok(())
    }

    /// Completed status reads and registered directory watches.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn observations(&self) -> (u64, usize) {
        (
            self.observations.checks.load(Ordering::Relaxed),
            self.observations.registrations.load(Ordering::Relaxed),
        )
    }

    #[cfg(test)]
    fn catalogue_reads(&self) -> u64 {
        self.observations.catalogue_reads.load(Ordering::Relaxed)
    }

    /// Scheduled passes over tracked projects, excluding foreground requests.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn ticks(&self) -> u64 {
        self.observations.ticks.load(Ordering::Relaxed)
    }

    fn send(&self, request: Request) -> Result<(), ProjectStatusMonitorError> {
        self.requests
            .try_send(request)
            .map_err(|error| match error {
                mpsc::TrySendError::Full(_) => ProjectStatusMonitorError::Busy,
                mpsc::TrySendError::Disconnected(_) => ProjectStatusMonitorError::Stopped,
            })
    }
}

#[derive(Clone, Default)]
struct CachedStatuses(Arc<Mutex<BTreeMap<ProjectId, CachedStatus>>>);

struct CachedStatus {
    entry: Entry,
    watch: ProjectStatusWatchObserver,
}

impl CachedStatuses {
    fn project_at(&self, path: &RepositoryRoot) -> Option<ViewerProject> {
        let cached = self.0.lock().ok()?;
        cached
            .values()
            .map(|cached| &cached.entry.project)
            .find(|project| project.path == *path)
            .cloned()
    }

    fn get_current(&self, projects: &[ViewerProject]) -> Option<Vec<ProjectStatusCheck>> {
        let cached = self.0.lock().ok()?;
        projects
            .iter()
            .map(|project| {
                let cached = cached.get(&project.id)?;
                (cached.entry.verified
                    && cached.entry.project == *project
                    && cached.watch.is_current()
                    && cached.entry.stamp.is_current()
                    && cached.watch.is_current())
                .then(|| cached.entry.check.clone())
            })
            .collect()
    }
}

struct Monitor {
    git: HybridGitClient,
    cached: CachedStatuses,
    workers: StatusWorkers,
    database: SqliteAppState,
    observations: Observations,
    watch: ProjectStatusWatch,
    wake: MonitorWake,
    watch_cancellation: AtomicBool,
    catalogue: BTreeMap<ProjectId, ViewerProject>,
    catalogue_read_at: Option<Instant>,
    catalogue_stale: Arc<AtomicBool>,
    catalogue_recovery_interval: Duration,
    retrack: bool,
    tracked: BTreeMap<ProjectId, Tracked>,
    free_slots: Vec<usize>,
    entries: BTreeMap<ProjectId, Entry>,
    subscribers: Vec<Subscriber>,
}

struct Tracked {
    slot: usize,
    project: ViewerProject,
    watched: bool,
    checked_at: Option<Instant>,
}

#[derive(Clone)]
struct Entry {
    project: ViewerProject,
    check: ProjectStatusCheck,
    stamp: RepositoryMetadataStamp,
    verified: bool,
}

impl Entry {
    fn from_read(
        project: ViewerProject,
        check: Result<ProjectStatusCheck, gtl_infra::git_client::status_workers::StatusWorkError>,
        stamp: RepositoryMetadataStamp,
        references: &[String],
    ) -> Self {
        let verified = check.is_ok() && stamp.is_current();
        let check = check.unwrap_or_else(|_| ProjectStatusCheck::unavailable(&project));
        let verified = verified
            && check
                .references(&project)
                .iter()
                .all(|reference| references.contains(reference));
        Self {
            project,
            check,
            stamp,
            verified,
        }
    }
}

struct Subscriber {
    ids: Vec<ProjectId>,
    updates: tokio::sync::mpsc::Sender<ViewerProjectStatusUpdate>,
    published: BTreeMap<ProjectId, ViewerProjectStatusUpdate>,
    retry: bool,
    /// Dropping it ends the task that wakes the monitor when `updates` closes, and with it that
    /// task's clone of `updates`, so the stream ends once the monitor drops this subscriber.
    _closed_wake_stop: oneshot::Sender<()>,
}

impl Monitor {
    fn run(mut self, requests: &mpsc::Receiver<Request>) {
        let mut tick_earliest = Instant::now();
        loop {
            let now = Instant::now();
            let wait = self
                .next_due_at(now)
                .max(tick_earliest)
                .saturating_duration_since(now);
            match requests.recv_timeout(wait) {
                Ok(Request::Fresh { projects, reply }) => {
                    let _ = reply.send(self.fresh(&projects));
                }
                Ok(Request::Subscribe {
                    ids,
                    updates,
                    closed_wake_stop,
                }) => self.subscribe(&ids, updates, closed_wake_stop),
                Ok(Request::Wake) => self.wake.received(),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            let now = Instant::now();
            if now >= self.next_due_at(now).max(tick_earliest) {
                self.tick();
                tick_earliest = Instant::now() + TICK_SPACING_MIN;
            }
        }
    }

    /// When the next tick has work. A subscriber makes it due while an update waits for room in
    /// its channel, and once its stream closes, which wakes the monitor.
    fn next_due_at(&self, now: Instant) -> Instant {
        if self.retrack
            || self
                .subscribers
                .iter()
                .any(|subscriber| subscriber.retry || subscriber.updates.is_closed())
            || self.catalogue_stale.load(Ordering::Acquire)
        {
            return now;
        }
        let catalogue_due_at = self
            .catalogue_read_at
            .map_or(now, |read_at| read_at + self.catalogue_recovery_interval);
        self.tracked
            .values()
            .filter(|tracked| tracked.watched)
            .flat_map(|tracked| {
                let reconcile_due_at = tracked.checked_at.map_or(now, |checked_at| {
                    checked_at + self.watch.interval(tracked.slot)
                });
                [
                    Some(reconcile_due_at),
                    self.watch.change_due_at(tracked.slot, now),
                ]
            })
            .flatten()
            .fold(catalogue_due_at, Instant::min)
    }

    fn tick(&mut self) {
        self.observations.ticks.fetch_add(1, Ordering::Relaxed);
        let subscribers = self.subscribers.len();
        self.subscribers
            .retain(|subscriber| !subscriber.updates.is_closed());
        self.retrack |= self.subscribers.len() != subscribers;
        if self.catalogue_stale.load(Ordering::Acquire)
            || self
                .catalogue_read_at
                .is_none_or(|read_at| read_at.elapsed() >= self.catalogue_recovery_interval)
        {
            self.read_catalogue();
        }
        if self.retrack {
            self.track();
        }
        let now = Instant::now();
        let due = self
            .tracked
            .values()
            .filter(|tracked| {
                tracked.watched
                    && tracked.checked_at.is_none_or(|checked_at| {
                        self.watch.changed(tracked.slot, now)
                            || now.duration_since(checked_at) >= self.watch.interval(tracked.slot)
                    })
            })
            .map(|tracked| tracked.project.clone())
            .collect::<Vec<_>>();
        self.check(due);
        self.retry_publishing();
    }

    fn fresh(&mut self, projects: &[ViewerProject]) -> Vec<ProjectStatusCheck> {
        let stale = projects
            .iter()
            .filter(|project| !self.is_current(project))
            .cloned()
            .collect();
        self.check(stale);
        projects
            .iter()
            .map(|project| {
                self.entries
                    .get(&project.id)
                    .filter(|entry| entry.project == *project)
                    .map_or_else(
                        || ProjectStatusCheck::unavailable(project),
                        |entry| entry.check.clone(),
                    )
            })
            .collect()
    }

    fn subscribe(
        &mut self,
        ids: &[ProjectId],
        updates: tokio::sync::mpsc::Sender<ViewerProjectStatusUpdate>,
        closed_wake_stop: oneshot::Sender<()>,
    ) {
        self.subscribers.push(Subscriber {
            ids: ids.to_vec(),
            updates,
            published: BTreeMap::new(),
            retry: false,
            _closed_wake_stop: closed_wake_stop,
        });
        self.retrack = true;
        self.publish(ids, false);
        self.read_catalogue();
        self.track();
        let projects = ids
            .iter()
            .filter_map(|id| self.catalogue.get(id).cloned())
            .collect::<Vec<_>>();
        self.fresh(&projects);
        self.publish(ids, true);
    }

    fn is_current(&self, project: &ViewerProject) -> bool {
        let (Some(entry), Some(tracked)) =
            (self.entries.get(&project.id), self.tracked.get(&project.id))
        else {
            return false;
        };
        entry.verified
            && entry.project == *project
            && tracked.project == *project
            && tracked.watched
            && self.watch.is_native(tracked.slot)
            && !self.watch.pending(tracked.slot)
            && entry.stamp.is_current()
    }

    fn read_catalogue(&mut self) {
        // Cleared first, so a write during this read is read again.
        self.catalogue_stale.store(false, Ordering::Release);
        let projects = self.database.block_on(async {
            let catalogue = self.database.catalogue_projects().await?;
            list_viewer_projects::by_status(
                ProjectStatusFilter::All,
                None,
                &catalogue,
                &mut *self.database.connection().await?,
            )
            .await
            .map_err(anyhow::Error::from)
        });
        self.observations
            .catalogue_reads
            .fetch_add(1, Ordering::Relaxed);
        match projects {
            Ok(projects) => {
                let catalogue = projects
                    .into_iter()
                    .map(|project| (project.id.clone(), project))
                    .collect::<BTreeMap<_, _>>();
                self.entries.retain(|id, _| catalogue.contains_key(id));
                if let Ok(mut cached) = self.cached.0.lock() {
                    cached.retain(|id, _| catalogue.contains_key(id));
                }
                self.retrack |= catalogue != self.catalogue;
                self.catalogue = catalogue;
                self.catalogue_read_at = Some(Instant::now());
            }
            Err(error) => {
                self.catalogue_stale.store(true, Ordering::Release);
                tracing::warn!(error = ?error, "project status catalogue unavailable");
            }
        }
    }

    fn track(&mut self) {
        let subscribed = self
            .subscribers
            .iter()
            .flat_map(|subscriber| subscriber.ids.iter())
            .collect::<BTreeSet<_>>();
        let wanted = self
            .catalogue
            .values()
            .filter(|project| {
                project.status == ProjectStatus::Active || subscribed.contains(&project.id)
            })
            .map(|project| (project.id.clone(), project.clone()))
            .collect::<BTreeMap<_, _>>();
        let removed = self
            .tracked
            .iter()
            .filter(|(id, tracked)| {
                wanted
                    .get(*id)
                    .is_none_or(|project| project.path != tracked.project.path)
            })
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for id in removed {
            if let Some(tracked) = self.tracked.remove(&id) {
                self.watch.detach(tracked.slot);
                self.free_slots.push(tracked.slot);
            }
        }
        for (id, project) in wanted {
            if let Some(tracked) = self.tracked.get_mut(&id) {
                tracked.project = project;
                continue;
            }
            let slot = self.allocate_slot();
            self.tracked.insert(
                id,
                Tracked {
                    slot,
                    project,
                    watched: false,
                    checked_at: None,
                },
            );
        }
        let started = Instant::now();
        for tracked in self.tracked.values_mut().filter(|tracked| !tracked.watched) {
            if started.elapsed() >= WATCH_SETUP_BUDGET {
                break;
            }
            self.watch.configure(
                tracked.slot,
                tracked.project.path.as_ref(),
                &self.watch_cancellation,
            );
            tracked.watched = true;
        }
        self.retrack = self.tracked.values().any(|tracked| !tracked.watched);
        self.observations
            .registrations
            .store(self.watch.registrations(), Ordering::Relaxed);
    }

    fn allocate_slot(&mut self) -> usize {
        if let Some(slot) = self.free_slots.pop() {
            return slot;
        }
        let slot = self.watch.slots();
        self.watch.resize(slot + 1);
        slot
    }

    fn check(&mut self, projects: Vec<ViewerProject>) {
        if projects.is_empty() {
            return;
        }
        let observers = projects
            .iter()
            .map(|project| {
                self.tracked
                    .get(&project.id)
                    .filter(|tracked| tracked.watched && tracked.project == *project)
                    .map(|tracked| self.watch.observer(tracked.slot))
            })
            .collect::<Vec<_>>();
        let now = Instant::now();
        for project in &projects {
            let Some(tracked) = self
                .tracked
                .get_mut(&project.id)
                .filter(|tracked| tracked.watched && tracked.project == *project)
            else {
                continue;
            };
            if self.watch.begin_check(tracked.slot) {
                self.watch.configure(
                    tracked.slot,
                    tracked.project.path.as_ref(),
                    &self.watch_cancellation,
                );
            }
            tracked.checked_at = Some(now);
        }
        let stamps = projects
            .iter()
            .map(|project| {
                let references = self.entries.get(&project.id).map_or_else(
                    || comparison_references(project),
                    |entry| entry.check.references(project),
                );
                let stamp = RepositoryMetadataStamp::read(
                    project.path.as_ref(),
                    references.iter().map(String::as_str),
                );
                (stamp, references)
            })
            .collect::<Vec<_>>();
        let git = self.git;
        let checks = self.workers.run(
            projects.iter().cloned().map(|project| {
                (project.path.clone(), move || {
                    ProjectStatusCheck::read(project, git)
                })
            }),
            STATUS_DEADLINE,
        );
        self.observations
            .checks
            .fetch_add(projects.len() as u64, Ordering::Relaxed);
        self.record_index(&projects, &checks);
        let mut ids = Vec::with_capacity(projects.len());
        for (((project, (stamp, references)), check), observer) in
            projects.into_iter().zip(stamps).zip(checks).zip(observers)
        {
            ids.push(project.id.clone());
            let id = project.id.clone();
            self.entries.insert(
                id.clone(),
                Entry::from_read(project, check, stamp, &references),
            );
            if let Some(observer) = observer
                && let Some(entry) = self.entries.get(&id)
                && let Ok(mut cached) = self.cached.0.lock()
            {
                cached.insert(
                    id,
                    CachedStatus {
                        entry: entry.clone(),
                        watch: observer,
                    },
                );
            }
        }
        self.publish(&ids, true);
    }

    fn record_index<Error>(
        &self,
        projects: &[ViewerProject],
        checks: &[Result<ProjectStatusCheck, Error>],
    ) {
        let recorded = self.database.block_on(async {
            let catalogue = self.database.catalogue_projects().await?;
            let mut connection = self.database.connection().await?;
            let mut transaction =
                sqlx::Connection::begin_with(&mut *connection, "BEGIN IMMEDIATE").await?;
            for (project, check) in projects.iter().zip(checks) {
                let status = check.as_ref().ok().and_then(|check| check.viewer.as_ref());
                status_index::record(project, status, &catalogue, &mut transaction).await?;
            }
            transaction.commit().await?;
            Ok::<_, anyhow::Error>(())
        });
        if let Err(error) = recorded {
            tracing::warn!(error = ?error, "project status index unavailable");
        }
    }

    /// Sends changed updates for `ids`; `settled` also reports projects missing from the
    /// catalogue as unavailable.
    fn publish(&mut self, ids: &[ProjectId], settled: bool) {
        let (entries, catalogue) = (&self.entries, &self.catalogue);
        for subscriber in &mut self.subscribers {
            let updates = ids
                .iter()
                .filter(|id| subscriber.ids.contains(id))
                .filter_map(|id| Some((id, subscriber_update(entries, catalogue, id, settled)?)))
                .collect::<Vec<_>>();
            for (id, update) in updates {
                subscriber.send(id, update);
            }
        }
    }

    fn retry_publishing(&mut self) {
        let mut retried = BTreeSet::new();
        for subscriber in &mut self.subscribers {
            if std::mem::take(&mut subscriber.retry) {
                retried.extend(subscriber.ids.iter().cloned());
            }
        }
        self.publish(&retried.into_iter().collect::<Vec<_>>(), true);
    }
}

fn subscriber_update(
    entries: &BTreeMap<ProjectId, Entry>,
    catalogue: &BTreeMap<ProjectId, ViewerProject>,
    id: &ProjectId,
    settled: bool,
) -> Option<ViewerProjectStatusUpdate> {
    let known = catalogue.contains_key(id);
    match entries.get(id) {
        Some(entry) if known || !settled => Some(entry.check.update(id)),
        _ if !known && settled => Some(ViewerProjectStatusUpdate::Unavailable(id.clone())),
        _ => None,
    }
}

impl Subscriber {
    fn send(&mut self, id: &ProjectId, update: ViewerProjectStatusUpdate) {
        if self.published.get(id) == Some(&update) {
            return;
        }
        match self.updates.try_send(update.clone()) {
            Ok(()) => {
                self.published.insert(id.clone(), update);
            }
            Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => self.retry = true,
            Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use gtl_application::ports::InMemoryProjectCatalogue;
    use gtl_models::projects::comparison::ComparisonBranch;

    use super::*;

    #[test]
    fn reads_retain_prior_stamps_and_require_all_discovered_references() {
        use gtl_models::git::{BranchName, CommitCount, GitRefName};
        let temporary = tempfile::tempdir().unwrap();
        let project = ViewerProject {
            id: ProjectId::try_new("TST").unwrap(),
            path: RepositoryRoot::try_new(temporary.path().to_path_buf()).unwrap(),
            name: ProjectName::try_new("cached").unwrap(),
            comparison_branch: ComparisonBranch::default(),
            status: ProjectStatus::Active,
            favorite: false,
        };
        let check = ProjectStatusCheck {
            repository: StatusResult::present(
                project.name.clone(),
                StatusHead::Branch {
                    name: BranchName::main(),
                    upstream: StatusUpstream::Tracking {
                        reference: GitRefName::try_new("origin/main").unwrap(),
                        ahead: CommitCount::default(),
                    },
                },
                StatusChanges::Clean,
            ),
            viewer: None,
        };
        let first_references = vec!["refs/heads/main".to_owned()];
        let references = check.references(&project);
        for candidate in [
            "refs/heads/main",
            "refs/remotes/origin/main",
            "refs/remotes/origin/HEAD",
        ] {
            assert!(references.contains(&candidate.to_owned()), "{candidate}");
        }
        std::fs::create_dir_all(temporary.path().join(".git/refs/remotes/origin")).unwrap();
        std::fs::write(temporary.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        let stamp =
            RepositoryMetadataStamp::read(temporary.path(), references.iter().map(String::as_str));
        let first = Entry::from_read(
            project.clone(),
            Ok(check.clone()),
            stamp.clone(),
            &first_references,
        );
        assert!(!first.verified);
        let complete = Entry::from_read(
            project.clone(),
            Ok(check.clone()),
            stamp.clone(),
            &references,
        );
        assert!(complete.verified);
        assert_eq!(complete.stamp, stamp);
        std::fs::write(
            temporary.path().join(".git/refs/remotes/origin/main"),
            "changed",
        )
        .unwrap();
        assert!(!complete.stamp.is_current());
        let raced = Entry::from_read(project, Ok(check), stamp.clone(), &references);
        assert!(!raced.verified);
        assert_eq!(raced.stamp, stamp);
    }

    #[tokio::test]
    async fn validated_cache_bypasses_a_busy_monitor_but_git_changes_do_not() {
        let temporary = tempfile::tempdir().unwrap();
        let project = ViewerProject {
            id: ProjectId::try_new("TST").unwrap(),
            path: RepositoryRoot::try_new(temporary.path().to_path_buf()).unwrap(),
            name: ProjectName::try_new("cached").unwrap(),
            comparison_branch: ComparisonBranch::default(),
            status: ProjectStatus::Active,
            favorite: false,
        };
        let mut watch = ProjectStatusWatch::new(1);
        watch.configure(0, temporary.path(), &AtomicBool::new(false));
        assert!(watch.is_native(0));
        let cached = CachedStatuses::default();
        cached.0.lock().unwrap().insert(
            project.id.clone(),
            CachedStatus {
                entry: Entry {
                    stamp: RepositoryMetadataStamp::read(temporary.path(), []),
                    project: project.clone(),
                    check: ProjectStatusCheck {
                        repository: StatusResult::absent(project.name.clone()),
                        viewer: None,
                    },
                    verified: true,
                },
                watch: watch.observer(0),
            },
        );
        let (requests, _receiver) = mpsc::sync_channel(1);
        let requests = Arc::new(requests);
        let (updates, _updates_receiver) = tokio::sync::mpsc::channel(1);
        assert!(
            requests
                .try_send(Request::Subscribe {
                    ids: vec![],
                    updates,
                    closed_wake_stop: oneshot::channel().0,
                })
                .is_ok()
        );
        let monitor = ProjectStatusMonitor {
            wake: MonitorWake::new(&requests),
            requests,
            cached,
            observations: Observations::default(),
        };
        let checks = monitor.fresh(vec![project.clone()]).await.unwrap();
        assert_eq!(checks.len(), 1);
        assert_eq!(
            checks[0].repository,
            StatusResult::absent(project.name.clone())
        );
        std::fs::create_dir(temporary.path().join(".git")).unwrap();
        assert!(matches!(
            monitor.fresh(vec![project]).await,
            Err(ProjectStatusMonitorError::Busy)
        ));
    }

    async fn monitor_with_catalogue_recovery(
        data_root: &std::path::Path,
        catalogue: &Arc<InMemoryProjectCatalogue>,
        interval: Duration,
    ) -> anyhow::Result<(ProjectStatusMonitor, SqliteAppState)> {
        let database =
            SqliteAppState::open_for_test_with_catalogue(data_root, catalogue.clone()).await?;
        let monitor = ProjectStatusMonitor::start_with_catalogue_recovery(
            HybridGitClient,
            StatusWorkers::start()?,
            database.clone(),
            interval,
        )?;
        wait_until(|| monitor.catalogue_reads() > 0)?;
        Ok((monitor, database))
    }

    fn wait_until(mut condition: impl FnMut() -> bool) -> anyhow::Result<()> {
        let started = Instant::now();
        while !condition() {
            anyhow::ensure!(
                started.elapsed() < Duration::from_secs(10),
                "condition timed out"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    /// A catalogue that holds the repository's project, which the module keeps no settings for
    /// yet.
    fn catalogue_with(
        repository: &gtl_infra::testing::TestRepository,
    ) -> Arc<InMemoryProjectCatalogue> {
        let catalogue = Arc::new(InMemoryProjectCatalogue::default());
        catalogue.insert(test_project(repository));
        catalogue
    }

    fn test_project(
        repository: &gtl_infra::testing::TestRepository,
    ) -> gtl_models::projects::catalogue::Project {
        gtl_application::utils::catalogue_project(
            "TST",
            "Test",
            &repository.path().to_string_lossy(),
        )
    }

    /// Keeps settings for the test project, making it a git project.
    async fn insert_settings(database: &SqliteAppState) -> anyhow::Result<()> {
        sqlx::query("INSERT INTO git_project_settings (project_id) VALUES ('TST')")
            .execute(&mut *database.connection().await?)
            .await?;
        Ok(())
    }

    fn status_index_rows(database: &SqliteAppState) -> i64 {
        database.block_on(async {
            sqlx::query_scalar("SELECT count(*) FROM git_project_status_index")
                .fetch_one(&mut *database.connection().await.unwrap())
                .await
                .unwrap()
        })
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn catalogue_writes_wake_the_monitor_but_its_own_status_writes_do_not()
    -> anyhow::Result<()> {
        let data = tempfile::tempdir()?;
        let repository = gtl_infra::testing::TestRepository::new();
        repository.commit_all("initial");
        let (monitor, database) = monitor_with_catalogue_recovery(
            data.path(),
            &catalogue_with(&repository),
            Duration::from_secs(3600),
        )
        .await?;
        assert_eq!(monitor.catalogue_reads(), 1);
        insert_settings(&database).await?;
        wait_until(|| monitor.observations().0 > 0)?;
        wait_until(|| status_index_rows(&database) == 1)?;
        let catalogue_reads = monitor.catalogue_reads();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(monitor.catalogue_reads(), catalogue_reads);
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn writes_the_monitor_cannot_observe_reach_it_only_through_recovery() -> anyhow::Result<()>
    {
        let repository = gtl_infra::testing::TestRepository::new();
        repository.commit_all("initial");

        let data = tempfile::tempdir()?;
        let catalogue = catalogue_with(&repository);
        let (without_recovery, _database) =
            monitor_with_catalogue_recovery(data.path(), &catalogue, Duration::from_secs(3600))
                .await?;
        insert_settings(
            &SqliteAppState::open_for_test_with_catalogue(data.path(), catalogue).await?,
        )
        .await?;
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(without_recovery.catalogue_reads(), 1);
        assert_eq!(without_recovery.observations().0, 0);

        let data = tempfile::tempdir()?;
        let catalogue = catalogue_with(&repository);
        let (with_recovery, _database) =
            monitor_with_catalogue_recovery(data.path(), &catalogue, Duration::from_millis(100))
                .await?;
        insert_settings(
            &SqliteAppState::open_for_test_with_catalogue(data.path(), catalogue).await?,
        )
        .await?;
        wait_until(|| with_recovery.observations().0 > 0)?;
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn core_catalogue_changes_wake_the_monitor() -> anyhow::Result<()> {
        let data = tempfile::tempdir()?;
        let repository = gtl_infra::testing::TestRepository::new();
        repository.commit_all("initial");
        let catalogue = Arc::new(InMemoryProjectCatalogue::default());
        let (monitor, database) =
            monitor_with_catalogue_recovery(data.path(), &catalogue, Duration::from_secs(3600))
                .await?;
        insert_settings(
            &SqliteAppState::open_for_test_with_catalogue(data.path(), catalogue.clone()).await?,
        )
        .await?;
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(monitor.observations().0, 0);

        catalogue.insert(test_project(&repository));

        wait_until(|| monitor.observations().0 > 0)?;
        wait_until(|| status_index_rows(&database) == 1)?;
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn foreground_requests_interrupt_an_idle_wait() -> anyhow::Result<()> {
        let data = tempfile::tempdir()?;
        let repository = gtl_infra::testing::TestRepository::new();
        repository.commit_all("initial");
        let (monitor, _database) = monitor_with_catalogue_recovery(
            data.path(),
            &Arc::default(),
            Duration::from_secs(3600),
        )
        .await?;
        let ticks = monitor.ticks();
        let project = ViewerProject {
            id: ProjectId::try_new("TST")?,
            path: repository.root(),
            name: ProjectName::try_new("fresh")?,
            comparison_branch: ComparisonBranch::default(),
            status: ProjectStatus::Active,
            favorite: false,
        };
        let checks =
            tokio::time::timeout(Duration::from_secs(5), monitor.fresh(vec![project])).await??;
        assert_eq!(checks.len(), 1);
        assert!(checks[0].viewer.is_some());
        assert_eq!(monitor.ticks(), ticks);
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn subscriptions_end_when_the_monitor_stops() -> anyhow::Result<()> {
        let data = tempfile::tempdir()?;
        let (monitor, _database) = monitor_with_catalogue_recovery(
            data.path(),
            &Arc::default(),
            Duration::from_secs(3600),
        )
        .await?;
        let (updates, mut received) = tokio::sync::mpsc::channel(2);
        monitor.subscribe(vec![ProjectId::try_new("TST")?], updates)?;
        drop(monitor);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::timeout_at(deadline, received.recv())
            .await?
            .is_some()
        {}
        Ok(())
    }

    #[test]
    fn wakes_coalesce_and_never_keep_the_monitor_running() {
        let (requests, receiver) = mpsc::sync_channel(4);
        let requests = Arc::new(requests);
        let wake = MonitorWake::new(&requests);
        wake.send();
        wake.send();
        assert!(matches!(receiver.try_recv(), Ok(Request::Wake)));
        assert!(receiver.try_recv().is_err());
        wake.received();
        wake.send();
        assert!(matches!(receiver.try_recv(), Ok(Request::Wake)));
        wake.received();
        drop(requests);
        wake.send();
        assert!(matches!(
            receiver.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
    }
}
