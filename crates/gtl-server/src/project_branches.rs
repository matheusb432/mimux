//! The branch state of every active project, which every `WatchProjectBranches` stream shares,
//! each narrowed to its scope filter, and the background fetch that keeps their behind counts
//! current.
//!
//! One worker keeps the state while anything watches it. Each project's status comes from the
//! status monitor's updates; a project whose status changed, or every project after a fetch
//! round, has its branch compared with its remotes and its linked worktrees read again, and every
//! project's linked worktrees are read again on a short interval, since the monitor does not
//! watch them. The fetcher runs a round every few minutes, whether or not anything watches: it
//! fetches a peer's copy of a checkout once the box sync's probe shows the copy holds a branch tip
//! or tag this box has not fetched from it, so a round costs a peer one connection while nothing
//! moved there and leaves alone a peer that does not answer. Each project's `origin`, which is
//! GitHub, is fetched on a longer interval, as [`OriginFetches`] decides, and in a round of its
//! own when a Branches panel opens.
//! [`crate::box_sync`] probes the peers and converges their remotes before the fetch and
//! fast-forwards checkouts from the peers after it.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use futures_util::{StreamExt as _, stream};
use gtl_application::{
    ports::GitClient as _,
    projects::{
        branches::{self, BranchRemotes, RemoteFetch},
        get_project_scope::{self, GetProjectScope},
        list_viewer_projects,
    },
    repositories::get_worktree_statuses::GetWorktreeStatuses,
};
use gtl_infra::git_client::HybridGitClient;
use gtl_models::{
    failure::ProjectFailure,
    git::RemoteName,
    projects::{
        branches::{
            CheckoutHead, LinkedWorktrees, ProjectBranches, ProjectBranchesSnapshot,
            ProjectCheckout,
        },
        catalogue::{ProjectId, ProjectStatusFilter},
        scope::{ProjectScope, ProjectScopeFilter},
    },
    repository::status::RepositoryStatus,
};
use gtl_wire::viewer::projects::{ViewerProject, ViewerProjectStatusUpdate};
use tokio::sync::{Notify, mpsc, watch};

use crate::{
    box_sync::{PeerCopy, SharedCheckout},
    state::AppState,
};

/// How often the fetcher runs a round, which converges and fast-forwards the checkouts the boxes
/// share.
const FETCH_INTERVAL: Duration = Duration::from_mins(5);
/// How often a round also fetches each project's `origin`, which asks GitHub.
const ORIGIN_FETCH_INTERVAL: Duration = Duration::from_mins(30);
/// A Branches panel that opens this soon after a round that fetched `origin` ended starts no round.
const ORIGIN_FETCH_ON_OPEN_SPACING: Duration = Duration::from_mins(1);
/// The first round waits for the server's start to settle.
const FETCH_FIRST_DELAY: Duration = Duration::from_secs(30);
const FETCHES_CONCURRENT_MAX: usize = 4;
/// How often linked worktrees, and the catalogue and scope, are read again while watched.
const REFRESH_INTERVAL: Duration = Duration::from_secs(15);
const READS_CONCURRENT_MAX: usize = 8;
/// Status updates that arrive this close together are read as one change.
const STATUS_SETTLE: Duration = Duration::from_millis(200);
/// The longest a steady run of status updates can hold back the next read.
const STATUS_SETTLE_MAX: Duration = Duration::from_secs(2);
const STATUS_UPDATES_PER_PROJECT: usize = 2;

pub(crate) type SharedSnapshot = Option<Arc<BranchesRead>>;

/// What the worker last read: every active project's branch state and the default scope beside it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct BranchesRead {
    projects: ProjectBranchesSnapshot,
    default_scope: DefaultScopeRead,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DefaultScopeRead {
    /// The catalogue's scope could not be read, so the default scope covers nothing.
    Unreadable,
    /// No mimux profile is active.
    Unset,
    Scope(ProjectScope),
}

impl BranchesRead {
    /// The projects `filter` covers, as [`get_project_scope::resolve`] decides for other queries.
    fn select(
        &self,
        filter: ProjectScopeFilter,
    ) -> Result<ProjectBranchesSnapshot, ProjectFailure> {
        let scope = match (filter, &self.default_scope) {
            (ProjectScopeFilter::All, _)
            | (ProjectScopeFilter::DefaultScope, DefaultScopeRead::Unset) => None,
            (ProjectScopeFilter::DefaultScopeOnly, DefaultScopeRead::Unset) => {
                return Err(ProjectFailure::ScopeUnset);
            }
            (_, DefaultScopeRead::Unreadable) => return Ok(ProjectBranchesSnapshot::default()),
            (_, DefaultScopeRead::Scope(scope)) => Some(scope),
        };
        let Some(scope) = scope else {
            return Ok(self.projects.clone());
        };
        Ok(ProjectBranchesSnapshot::new(
            self.projects
                .projects()
                .iter()
                .filter(|project| scope.contains(&project.id))
                .cloned()
                .collect(),
        ))
    }
}

/// The remote names of the other boxes, which name their peer remotes in each checkout, and the
/// one this box's branches track.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitPeers {
    remotes: Vec<RemoteName>,
    upstream: Option<RemoteName>,
}

impl GitPeers {
    /// Takes each box name that is a valid remote name, and leaves out the rest.
    pub fn from_box_names<Name: Into<String>>(names: impl IntoIterator<Item = Name>) -> Self {
        Self {
            remotes: names
                .into_iter()
                .filter_map(|name| RemoteName::try_new(name.into()).ok())
                .collect(),
            upstream: None,
        }
    }

    /// Names the box whose branches this box's checkouts track; a name that is not among the
    /// peers is ignored.
    #[must_use]
    pub fn with_upstream<Name: Into<String>>(mut self, upstream: Option<Name>) -> Self {
        self.upstream = upstream
            .and_then(|name| RemoteName::try_new(name.into()).ok())
            .filter(|upstream| self.remotes.contains(upstream));
        self
    }

    pub(crate) fn remotes(&self) -> &[RemoteName] {
        &self.remotes
    }

    pub(crate) const fn upstream(&self) -> Option<&RemoteName> {
        self.upstream.as_ref()
    }
}

/// How the git module reaches the other boxes: their remote names, and their checkouts for the
/// box sync.
#[derive(Clone)]
pub struct GitBoxSync {
    pub peers: GitPeers,
    pub box_sync_default: bool,
    pub periodic_fetch: bool,
    pub peer_checkouts: gtl_application::ports::SharedPeerCheckouts,
}

/// Branches a push moved, which the worker compares with their remotes on its next pass
/// instead of waiting for the status monitor to see the remote-tracking refs change.
#[derive(Debug, Default)]
enum PushedBranches {
    #[default]
    None,
    Projects(BTreeSet<ProjectId>),
    Every,
}

/// What watchers and the services share with the worker and the fetcher.
#[derive(Clone)]
pub(crate) struct ProjectBranchesHub {
    snapshot: watch::Sender<SharedSnapshot>,
    pub(crate) peers: GitPeers,
    box_sync_default: bool,
    periodic_fetch: bool,
    remotes: BranchRemotes,
    /// Wakes the worker when a watcher joins, a push finished, or a fetch round ended.
    wake: Arc<Notify>,
    pushed_branches: Arc<Mutex<PushedBranches>>,
    /// Counts finished fetch rounds, so the worker compares every branch again after one.
    fetch_rounds: watch::Sender<u64>,
    /// Counts requests for a fetch round ahead of schedule.
    round_requests: watch::Sender<u64>,
    /// Holds a request from a Branches panel that opened, for a round that fetches `origin`.
    panel_opened: Arc<Notify>,
    /// The last request a finished fetch round started after.
    rounds_served: watch::Sender<u64>,
}

impl ProjectBranchesHub {
    pub(crate) fn new(peers: GitPeers, box_sync_default: bool, periodic_fetch: bool) -> Self {
        Self {
            box_sync_default,
            periodic_fetch,
            snapshot: watch::Sender::new(None),
            remotes: BranchRemotes::new(peers.remotes.iter().cloned()),
            peers,
            wake: Arc::new(Notify::new()),
            pushed_branches: Arc::new(Mutex::new(PushedBranches::None)),
            fetch_rounds: watch::Sender::new(0),
            round_requests: watch::Sender::new(0),
            panel_opened: Arc::new(Notify::new()),
            rounds_served: watch::Sender::new(0),
        }
    }

    /// Has the fetcher run a round that fetches `origin` once the running one ended and the
    /// server's start settled, unless one ended moments ago; requests that arrive meanwhile count
    /// as one.
    pub(crate) fn panel_opened(&self) {
        self.panel_opened.notify_one();
    }

    /// Has the fetcher run a round now rather than on schedule, and returns once a round that
    /// started after the request ended.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) async fn run_round(&self) {
        let mut request = 0;
        self.round_requests.send_modify(|requests| {
            *requests += 1;
            request = *requests;
        });
        let _ = self
            .rounds_served
            .subscribe()
            .wait_for(|served| *served >= request)
            .await;
    }

    /// Follows the state, which is `None` until the worker read it.
    pub(crate) fn subscribe(&self) -> watch::Receiver<SharedSnapshot> {
        let receiver = self.snapshot.subscribe();
        self.wake.notify_one();
        receiver
    }

    /// Has the worker compare `project`'s branch with its remotes at once, after a push to it.
    pub(crate) fn pushed(&self, project: ProjectId) {
        {
            let mut pushed = self.lock_pushed();
            match &mut *pushed {
                PushedBranches::None => {
                    *pushed = PushedBranches::Projects(BTreeSet::from([project]));
                }
                PushedBranches::Projects(projects) => {
                    projects.insert(project);
                }
                PushedBranches::Every => {}
            }
        }
        self.wake.notify_one();
    }

    /// Has the worker compare every branch with its remotes at once, after Push all.
    pub(crate) fn pushed_every(&self) {
        *self.lock_pushed() = PushedBranches::Every;
        self.wake.notify_one();
    }

    fn take_pushed(&self) -> PushedBranches {
        std::mem::take(&mut *self.lock_pushed())
    }

    fn lock_pushed(&self) -> std::sync::MutexGuard<'_, PushedBranches> {
        self.pushed_branches
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// One watcher's follow of the branch state, sent whole on each change.
pub type ProjectBranchUpdates = tokio_stream::wrappers::ReceiverStream<
    Result<gtl_wire::v1::WatchProjectBranchesResponse, tonic::Status>,
>;

/// Opens branch state watches under the module's watcher limit, for its `WatchProjectBranches`
/// service and for mimux-server's browser streams.
#[derive(Clone)]
pub struct ProjectBranchWatches {
    hub: ProjectBranchesHub,
    admission: Arc<tokio::sync::Semaphore>,
}

impl ProjectBranchWatches {
    pub(crate) fn new(state: &AppState) -> Self {
        Self {
            hub: state.project_branches.clone(),
            admission: Arc::clone(&state.project_branch_watches),
        }
    }

    /// Follows the branch state of the active projects `filter` covers, sending it once the
    /// worker has read it and again on each change, until the receiver closes.
    /// `ProjectScopeFilter::DefaultScopeOnly` ends the stream with the scope's unset failure
    /// while no mimux profile is active.
    ///
    /// # Errors
    ///
    /// Returns the module's busy failure while the watcher limit is reached.
    pub fn watch(&self, filter: ProjectScopeFilter) -> Result<ProjectBranchUpdates, tonic::Status> {
        let admission = Arc::clone(&self.admission)
            .try_acquire_owned()
            .map_err(|_| crate::services::status::status(&gtl_models::failure::Failure::Busy))?;
        let snapshots = self.hub.subscribe();
        let (sender, receiver) = mpsc::channel(2);
        tokio::spawn(async move {
            let _admission = admission;
            forward_snapshots(snapshots, filter, sender).await;
        });
        Ok(tokio_stream::wrappers::ReceiverStream::new(receiver))
    }
}

/// Sends each state the worker reads that changes what `filter` covers, until the watcher goes
/// away or the worker stops.
async fn forward_snapshots(
    mut snapshots: watch::Receiver<SharedSnapshot>,
    filter: ProjectScopeFilter,
    sender: mpsc::Sender<Result<gtl_wire::v1::WatchProjectBranchesResponse, tonic::Status>>,
) {
    let mut sent = None;
    loop {
        let read = snapshots.borrow_and_update().clone();
        if let Some(read) = read
            && !forward_read(&read, filter, &mut sent, &sender).await
        {
            return;
        }
        tokio::select! {
            () = sender.closed() => return,
            changed = snapshots.changed() => if changed.is_err() { return; },
        }
    }
}

/// Sends what `filter` covers of `read` unless `sent` already holds it; false once the watcher
/// went away or the stream ended on the filter's failure.
async fn forward_read(
    read: &BranchesRead,
    filter: ProjectScopeFilter,
    sent: &mut Option<ProjectBranchesSnapshot>,
    sender: &mpsc::Sender<Result<gtl_wire::v1::WatchProjectBranchesResponse, tonic::Status>>,
) -> bool {
    let snapshot = match read.select(filter) {
        Ok(snapshot) => snapshot,
        Err(failure) => {
            let _ = sender
                .send(Err(crate::services::status::status(&failure)))
                .await;
            return false;
        }
    };
    if sent.as_ref() == Some(&snapshot) {
        return true;
    }
    let response = gtl_wire::proto::project_branches::encode_snapshot(&snapshot);
    let delivered = sender.send(Ok(response)).await.is_ok();
    *sent = Some(snapshot);
    delivered
}

/// The worker's and fetcher's tasks, which end when the module stops.
pub(crate) struct ProjectBranchesTasks(Vec<tokio::task::JoinHandle<()>>);

impl ProjectBranchesTasks {
    pub(crate) fn start(state: &AppState) -> Self {
        Self(vec![
            tokio::spawn(follow(state.clone())),
            tokio::spawn(fetch_periodically(state.clone())),
        ])
    }

    pub(crate) fn stop(self) {
        for task in self.0 {
            task.abort();
        }
    }
}

async fn read_default_scope(state: &AppState) -> DefaultScopeRead {
    let scope =
        get_project_scope::execute(GetProjectScope, state.database.project_catalogue().as_ref())
            .await;
    match scope {
        Ok(Some(scope)) => DefaultScopeRead::Scope(scope),
        Ok(None) => DefaultScopeRead::Unset,
        Err(error) => {
            tracing::warn!(error = ?error, "project scope unavailable for branch state");
            DefaultScopeRead::Unreadable
        }
    }
}

#[derive(Default)]
struct ActiveProjects {
    projects: Vec<ViewerProject>,
    overrides: BTreeMap<ProjectId, bool>,
}

/// A failed settings read must leave even globally opted-in checkouts alone.
async fn active_projects(state: &AppState) -> ActiveProjects {
    let projects = async {
        let catalogue = state.database.catalogue_projects().await?;
        let mut connection = state.database.connection().await?;
        let projects = list_viewer_projects::by_status(
            ProjectStatusFilter::Active,
            None,
            &catalogue,
            &mut connection,
        )
        .await?;
        let overrides = gtl_application::projects::box_sync::overrides(&mut connection).await?;
        Ok::<_, anyhow::Error>(ActiveProjects {
            projects,
            overrides,
        })
    }
    .await;
    projects.unwrap_or_else(|error| {
        tracing::warn!(error = ?error, "project catalogue unavailable for branch state");
        ActiveProjects::default()
    })
}

/// Why the fetcher considers a round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RoundCause {
    Schedule,
    /// A test asked for a round now.
    Requested,
    PanelOpened,
}

/// Whether a round fetches `origin` beside the peers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RoundOrigin {
    Fetch,
    Skip,
}

/// When the fetcher's rounds fetch `origin`: on the round after [`ORIGIN_FETCH_INTERVAL`]
/// passed since the last round that fetched it ended, and when a Branches panel opens, unless
/// such a round ended within [`ORIGIN_FETCH_ON_OPEN_SPACING`].
#[derive(Debug, Default)]
struct OriginFetches {
    last_ended: Option<tokio::time::Instant>,
}

impl OriginFetches {
    /// Whether a round `cause` brings at `now` fetches `origin`; `None` when the round should
    /// not run.
    fn plan(
        &self,
        cause: RoundCause,
        periodic_fetch: bool,
        now: tokio::time::Instant,
    ) -> Option<RoundOrigin> {
        let since_last = |spacing| {
            self.last_ended
                .is_none_or(|ended| now.saturating_duration_since(ended) >= spacing)
        };
        match cause {
            RoundCause::Requested => Some(RoundOrigin::Fetch),
            RoundCause::Schedule if periodic_fetch && since_last(ORIGIN_FETCH_INTERVAL) => {
                Some(RoundOrigin::Fetch)
            }
            RoundCause::Schedule => Some(RoundOrigin::Skip),
            RoundCause::PanelOpened if since_last(ORIGIN_FETCH_ON_OPEN_SPACING) => {
                Some(RoundOrigin::Fetch)
            }
            RoundCause::PanelOpened => None,
        }
    }

    fn round_ended(&mut self, origin: RoundOrigin, now: tokio::time::Instant) {
        if origin == RoundOrigin::Fetch {
            self.last_ended = Some(now);
        }
    }
}

async fn fetch_periodically(state: AppState) {
    let hub = state.project_branches.clone();
    let state = &state;
    run_rounds(&hub, |origin| fetch_round(state, origin)).await;
}

/// Runs a round with `run_round` on schedule, when a test requests one, and when a Branches panel
/// opened, one at a time; the first waits for the server's start to settle, an open included.
async fn run_rounds<Round: Future<Output = ()>>(
    hub: &ProjectBranchesHub,
    mut run_round: impl FnMut(RoundOrigin) -> Round,
) {
    let mut requests = hub.round_requests.subscribe();
    let mut origin_fetches = OriginFetches::default();
    let settled = tokio::time::Instant::now() + FETCH_FIRST_DELAY;
    let mut next_scheduled = settled;
    loop {
        let cause = wait_for_round(hub, &mut requests, next_scheduled, settled).await;
        let Some(origin) =
            origin_fetches.plan(cause, hub.periodic_fetch, tokio::time::Instant::now())
        else {
            continue;
        };
        let request = *requests.borrow_and_update();
        run_round(origin).await;
        origin_fetches.round_ended(origin, tokio::time::Instant::now());
        hub.fetch_rounds.send_modify(|rounds| *rounds += 1);
        hub.rounds_served.send_replace(request);
        hub.wake.notify_one();
        next_scheduled = tokio::time::Instant::now() + FETCH_INTERVAL;
    }
}

/// Waits until `scheduled`, or less when a round is requested or, once `settled` passed, a
/// Branches panel opened.
async fn wait_for_round(
    hub: &ProjectBranchesHub,
    requests: &mut watch::Receiver<u64>,
    scheduled: tokio::time::Instant,
    settled: tokio::time::Instant,
) -> RoundCause {
    let panel_opened = async {
        tokio::time::sleep_until(settled).await;
        hub.panel_opened.notified().await;
    };
    tokio::select! {
        () = tokio::time::sleep_until(scheduled) => RoundCause::Schedule,
        Ok(()) = requests.changed() => RoundCause::Requested,
        () = panel_opened => RoundCause::PanelOpened,
    }
}

/// Converges the peer remotes of the checkouts the other boxes hold too, fetches the peers' copies
/// that moved, and every active project's `origin` unless `origin` skips it, then fast-forwards
/// those checkouts from the peers.
async fn fetch_round(state: &AppState, origin: RoundOrigin) {
    let ActiveProjects {
        projects,
        overrides,
    } = active_projects(state).await;
    let enabled = projects.iter().filter(|project| {
        overrides
            .get(&project.id)
            .copied()
            .unwrap_or(state.project_branches.box_sync_default)
    });
    let shared = crate::box_sync::shared_checkouts(state, enabled).await;
    crate::box_sync::converge_remotes(state, &shared).await;
    fetch_projects(state, projects, &shared, origin).await;
    crate::box_sync::fast_forward(state, &shared).await;
}

async fn fetch_projects(
    state: &AppState,
    projects: Vec<ViewerProject>,
    shared: &[SharedCheckout],
    origin: RoundOrigin,
) {
    let peer_copies = crate::box_sync::peer_copies(shared);
    stream::iter(projects)
        .map(|project| {
            let git = state.git;
            let peers = peer_copies.get(&project.path).cloned().unwrap_or_default();
            tokio::task::spawn_blocking(move || fetch_project(git, &project, &peers, origin))
        })
        .buffer_unordered(FETCHES_CONCURRENT_MAX)
        .for_each(|_| async {})
        .await;
}

/// Fetches the project's `origin` unless `origin` skips it, and each of `peers`, the copies of
/// its checkout the round's probe found, whose fetch [`branches::peer_fetch_is_due`].
fn fetch_project(
    git: HybridGitClient,
    project: &ViewerProject,
    peers: &[PeerCopy],
    origin: RoundOrigin,
) {
    if !git.repo_present(&project.path) {
        return;
    }
    let remotes = (origin == RoundOrigin::Fetch)
        .then(RemoteName::origin)
        .into_iter()
        .chain(
            peers
                .iter()
                .filter(|copy| {
                    branches::peer_fetch_is_due(&git, &project.path, &copy.peer, copy.refs.as_ref())
                })
                .map(|copy| copy.peer.clone()),
        )
        .collect::<Vec<_>>();
    let failures = branches::fetch_remotes(&git, &project.path, &remotes)
        .into_iter()
        .filter_map(|(remote, fetched)| match fetched {
            RemoteFetch::Failed(detail) => Some((remote, detail)),
            RemoteFetch::Fetched => None,
        });
    for (remote, detail) in failures {
        tracing::debug!(
            project = %project.id,
            %remote,
            detail,
            "fetching a compared remote failed"
        );
    }
}

/// Follows `project`, reading its branch again when its catalogue entry changed.
fn track_project(followed: &mut BTreeMap<ProjectId, Followed>, project: ViewerProject) {
    match followed.get_mut(&project.id) {
        Some(entry) if entry.project == project => {}
        Some(entry) => {
            entry.status_changed = true;
            entry.project = project;
        }
        None => {
            followed.insert(
                project.id.clone(),
                Followed {
                    project,
                    status: None,
                    status_changed: true,
                    head: None,
                    linked: None,
                },
            );
        }
    }
}

/// Which present checkouts a pass reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PassReads {
    /// Those whose status changed.
    StatusChanged,
    /// Every one, which reads again the linked worktrees the status monitor does not watch.
    Every,
}

/// One present checkout a pass reads.
struct CheckoutRead {
    id: ProjectId,
    path: gtl_models::paths::RepositoryRoot,
    /// Its head when its status changed, which compares its branch with its remotes again.
    changed_head: Option<gtl_models::repository::status::StatusHead>,
}

/// One project's last status and its branch state read from it.
struct Followed {
    project: ViewerProject,
    status: Option<RepositoryStatus>,
    /// Whether the status changed since its remotes were compared.
    status_changed: bool,
    head: Option<CheckoutHead>,
    linked: Option<LinkedWorktrees>,
}

async fn follow(state: AppState) {
    let hub = state.project_branches.clone();
    let mut fetch_rounds = hub.fetch_rounds.subscribe();
    let mut followed = BTreeMap::<ProjectId, Followed>::new();
    let mut status_updates: Option<mpsc::Receiver<ViewerProjectStatusUpdate>> = None;
    let mut every_pass_due_at = tokio::time::Instant::now();
    loop {
        if hub.snapshot.receiver_count() == 0 {
            followed.clear();
            status_updates = None;
            hub.snapshot.send_replace(None);
            hub.wake.notified().await;
            continue;
        }
        let ActiveProjects {
            projects,
            overrides,
        } = active_projects(&state).await;
        let default_scope = read_default_scope(&state).await;
        let ids = projects
            .iter()
            .map(|project| project.id.clone())
            .collect::<BTreeSet<_>>();
        if status_updates.is_none() || !followed.keys().eq(ids.iter()) {
            followed.retain(|id, _| ids.contains(id));
            status_updates = subscribe_statuses(&state, &ids);
        }
        for project in projects {
            track_project(&mut followed, project);
        }
        let pushed = hub.take_pushed();
        if let Some(updates) = status_updates.as_mut() {
            let settle = match pushed {
                PushedBranches::None => STATUS_SETTLE,
                PushedBranches::Projects(_) | PushedBranches::Every => Duration::ZERO,
            };
            drain_statuses(updates, &mut followed, settle, STATUS_SETTLE_MAX).await;
        }
        mark_pushed(&mut followed, pushed);
        let pass = if tokio::time::Instant::now() >= every_pass_due_at {
            PassReads::Every
        } else {
            PassReads::StatusChanged
        };
        read_branches(&state, &mut followed, pass).await;
        if pass == PassReads::Every {
            every_pass_due_at = tokio::time::Instant::now() + REFRESH_INTERVAL;
        }
        let read = BranchesRead {
            projects: ProjectBranchesSnapshot::new(
                followed
                    .values()
                    .filter_map(|entry| {
                        branches_of(
                            entry,
                            overrides.get(&entry.project.id).copied(),
                            hub.box_sync_default,
                        )
                    })
                    .collect(),
            ),
            default_scope,
        };
        hub.snapshot.send_if_modified(|current| {
            if current.as_deref() == Some(&read) {
                return false;
            }
            *current = Some(Arc::new(read));
            true
        });
        tokio::select! {
            () = tokio::time::sleep_until(every_pass_due_at) => {}
            () = hub.wake.notified() => {}
            changed = fetch_rounds.changed() => {
                if changed.is_ok() {
                    for entry in followed.values_mut() {
                        entry.status_changed = true;
                    }
                }
            }
            update = next_status(&mut status_updates) => match update {
                Some(update) => record_status(&mut followed, update),
                None => status_updates = None,
            },
        }
    }
}

fn subscribe_statuses(
    state: &AppState,
    ids: &BTreeSet<ProjectId>,
) -> Option<mpsc::Receiver<ViewerProjectStatusUpdate>> {
    if ids.is_empty() {
        return None;
    }
    let (updates, received) = mpsc::channel(ids.len().saturating_mul(STATUS_UPDATES_PER_PROJECT));
    match state
        .project_statuses
        .subscribe(ids.iter().cloned().collect(), updates)
    {
        Ok(()) => Some(received),
        Err(error) => {
            tracing::warn!(error = ?error, "project statuses unavailable for branch state");
            None
        }
    }
}

async fn next_status(
    updates: &mut Option<mpsc::Receiver<ViewerProjectStatusUpdate>>,
) -> Option<ViewerProjectStatusUpdate> {
    match updates.as_mut() {
        Some(updates) => updates.recv().await,
        None => std::future::pending().await,
    }
}

/// Takes the updates that arrive until none follows within `settle`, or until `settle_max`
/// passed; a zero `settle` takes only those already waiting, so a pushed branch's state goes out
/// at once.
async fn drain_statuses(
    updates: &mut mpsc::Receiver<ViewerProjectStatusUpdate>,
    followed: &mut BTreeMap<ProjectId, Followed>,
    settle: Duration,
    settle_max: Duration,
) {
    let settled_by = tokio::time::Instant::now() + settle_max;
    loop {
        let quiet_by = (tokio::time::Instant::now() + settle).min(settled_by);
        let Ok(Some(update)) = tokio::time::timeout_at(quiet_by, updates.recv()).await else {
            return;
        };
        record_status(followed, update);
    }
}

fn mark_pushed(followed: &mut BTreeMap<ProjectId, Followed>, pushed: PushedBranches) {
    match pushed {
        PushedBranches::None => {}
        PushedBranches::Projects(projects) => {
            for project in projects {
                if let Some(entry) = followed.get_mut(&project) {
                    entry.status_changed = true;
                }
            }
        }
        PushedBranches::Every => {
            for entry in followed.values_mut() {
                entry.status_changed = true;
            }
        }
    }
}

fn record_status(followed: &mut BTreeMap<ProjectId, Followed>, update: ViewerProjectStatusUpdate) {
    let (id, status) = match update {
        ViewerProjectStatusUpdate::Status(status) => (status.project_id, Some(status.status)),
        ViewerProjectStatusUpdate::Unavailable(id) => (id, None),
    };
    if let Some(entry) = followed.get_mut(&id)
        && entry.status != status
    {
        entry.status = status;
        entry.status_changed = true;
    }
}

/// Reads the linked worktrees of each checkout `pass` selects, and compares the branches whose
/// status changed with their remotes.
async fn read_branches(
    state: &AppState,
    followed: &mut BTreeMap<ProjectId, Followed>,
    pass: PassReads,
) {
    let results = stream::iter(checkout_reads(followed, pass))
        .map(|read| {
            let state = state.clone();
            async move {
                let result = tokio::task::spawn_blocking(move || {
                    read_project(&state, &read.path, read.changed_head)
                })
                .await;
                (read.id, result)
            }
        })
        .buffer_unordered(READS_CONCURRENT_MAX)
        .collect::<Vec<_>>()
        .await;
    for (id, read) in results {
        let Some(entry) = followed.get_mut(&id) else {
            continue;
        };
        match read {
            Ok((head, linked)) => {
                if let Some(head) = head {
                    entry.head = Some(head);
                    entry.status_changed = false;
                }
                entry.linked = linked;
            }
            Err(error) => {
                tracing::warn!(error = ?error, project = %id, "reading branch state failed");
            }
        }
    }
}

fn checkout_reads(followed: &BTreeMap<ProjectId, Followed>, pass: PassReads) -> Vec<CheckoutRead> {
    followed
        .iter()
        .filter_map(|(id, entry)| {
            let RepositoryStatus::Present { head, .. } = entry.status.as_ref()? else {
                return None;
            };
            (entry.status_changed || pass == PassReads::Every).then(|| CheckoutRead {
                id: id.clone(),
                path: entry.project.path.clone(),
                changed_head: entry.status_changed.then(|| head.clone()),
            })
        })
        .collect()
}

/// The checkout's head compared with its remotes when `changed_head` says its status changed,
/// and its linked worktrees.
fn read_project(
    state: &AppState,
    path: &gtl_models::paths::RepositoryRoot,
    changed_head: Option<gtl_models::repository::status::StatusHead>,
) -> (Option<CheckoutHead>, Option<LinkedWorktrees>) {
    let head = changed_head.map(|head| {
        branches::read_checkout_head(&state.git, path, &head, &state.project_branches.remotes)
    });
    (head, read_linked(state, path))
}

/// The linked worktrees with work in them, without the primary checkout.
fn read_linked(
    state: &AppState,
    path: &gtl_models::paths::RepositoryRoot,
) -> Option<LinkedWorktrees> {
    if !state.git.may_have_linked_worktrees(path) {
        return None;
    }
    let statuses = state
        .worktree_statuses
        .read(
            GetWorktreeStatuses {
                repository_path: path.as_ref().to_path_buf(),
            },
            &state.database,
        )
        .inspect_err(|error| tracing::debug!(error = ?error, "linked worktrees unavailable"))
        .ok()?;
    let (base, worktrees) = statuses.into_parts();
    let worktrees = worktrees
        .into_iter()
        .filter(|worktree| base.primary() != Some(&worktree.path) && worktree.has_work())
        .collect::<Vec<_>>();
    (!worktrees.is_empty()).then_some(LinkedWorktrees { base, worktrees })
}

fn branches_of(
    entry: &Followed,
    box_sync: Option<bool>,
    box_sync_default: bool,
) -> Option<ProjectBranches> {
    let checkout = match entry.status.as_ref()? {
        RepositoryStatus::Absent => ProjectCheckout::Absent,
        RepositoryStatus::Present { changes, .. } => ProjectCheckout::Present {
            head: entry.head.clone()?,
            changes: *changes,
            linked: entry.linked.clone(),
        },
    };
    Some(ProjectBranches {
        box_sync,
        box_sync_default,
        id: entry.project.id.clone(),
        name: entry.project.name.clone(),
        checkout,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_steady_run_of_status_updates_stops_settling_at_its_limit() {
        let (updates, mut received) = mpsc::channel(4);
        let producer = tokio::spawn(send_updates_until_closed(updates));

        let drained = tokio::time::timeout(
            Duration::from_secs(5),
            drain_statuses(
                &mut received,
                &mut BTreeMap::new(),
                Duration::from_millis(100),
                Duration::from_millis(200),
            ),
        )
        .await;

        assert!(drained.is_ok(), "draining outlasted its limit");
        drop(received);
        producer.await.unwrap();
    }

    #[test]
    fn a_status_pass_reads_only_changed_checkouts_and_an_every_pass_reads_each_present_one() {
        let followed = BTreeMap::from([
            followed_project("CHG", Some(present_status()), true),
            followed_project("OLD", Some(present_status()), false),
            followed_project("ABS", Some(RepositoryStatus::Absent), true),
            followed_project("UNK", None, true),
        ]);
        let reads = |pass| {
            checkout_reads(&followed, pass)
                .into_iter()
                .map(|read| (read.id.to_string(), read.changed_head))
                .collect::<Vec<_>>()
        };

        assert_eq!(
            reads(PassReads::StatusChanged),
            [("CHG".to_owned(), Some(main_head()))]
        );
        assert_eq!(
            reads(PassReads::Every),
            [
                ("CHG".to_owned(), Some(main_head())),
                ("OLD".to_owned(), None)
            ],
            "every pass reads the linked worktrees of unchanged checkouts without comparing \
             their branches again"
        );
    }

    fn followed_project(
        id: &str,
        status: Option<RepositoryStatus>,
        status_changed: bool,
    ) -> (ProjectId, Followed) {
        let id = ProjectId::try_new(id).unwrap();
        let project = ViewerProject {
            id: id.clone(),
            path: gtl_models::paths::RepositoryRoot::try_new(
                std::env::temp_dir().join(id.as_ref()),
            )
            .unwrap(),
            name: gtl_models::paths::ProjectName::try_new(id.to_string()).unwrap(),
            comparison_branch: gtl_models::projects::comparison::ComparisonBranch::default(),
            status: gtl_models::projects::catalogue::ProjectStatus::Active,
            favorite: false,
        };
        let entry = Followed {
            project,
            status,
            status_changed,
            head: None,
            linked: None,
        };
        (id, entry)
    }

    fn present_status() -> RepositoryStatus {
        RepositoryStatus::Present {
            head: main_head(),
            changes: gtl_models::repository::status::StatusChanges::Clean,
        }
    }

    fn main_head() -> gtl_models::repository::status::StatusHead {
        gtl_models::repository::status::StatusHead::Branch {
            name: gtl_models::git::BranchName::main(),
            upstream: gtl_models::repository::status::StatusUpstream::Missing,
        }
    }

    #[test]
    fn disabling_periodic_fetch_keeps_peer_rounds_and_panel_refreshes() {
        let fetches = OriginFetches::default();
        let now = tokio::time::Instant::now();
        assert_eq!(
            fetches.plan(RoundCause::Schedule, false, now),
            Some(RoundOrigin::Skip)
        );
        assert_eq!(
            fetches.plan(RoundCause::PanelOpened, false, now),
            Some(RoundOrigin::Fetch)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn github_is_fetched_every_half_hour_and_on_a_settled_spaced_panel_opening() {
        let hub = ProjectBranchesHub::new(GitPeers::default(), false, true);
        let start = tokio::time::Instant::now();
        let origin_fetches = Arc::new(Mutex::new(Vec::new()));
        let rounds = tokio::spawn(run_fake_rounds(
            hub.clone(),
            Arc::clone(&origin_fetches),
            start,
        ));

        for opened_at in [
            Duration::ZERO,
            Duration::from_mins(1),
            Duration::from_mins(10),
            Duration::from_mins(12) + Duration::from_secs(30),
        ] {
            tokio::time::sleep_until(start + opened_at).await;
            hub.panel_opened();
        }
        tokio::time::sleep_until(start + Duration::from_mins(65)).await;
        rounds.abort();

        assert_eq!(
            *origin_fetches.lock().unwrap(),
            [
                FETCH_FIRST_DELAY,
                Duration::from_mins(10),
                Duration::from_mins(42),
            ],
            "opens before the first round, during a GitHub round, and within a minute of one \
             fetch nothing more; the 5-minute rounds between fetch only from the peers"
        );
    }

    async fn run_fake_rounds(
        hub: ProjectBranchesHub,
        fetches: Arc<Mutex<Vec<Duration>>>,
        start: tokio::time::Instant,
    ) {
        run_rounds(&hub, |origin| fake_round(&fetches, start, origin)).await;
    }

    /// A round that takes a while when it asks GitHub, which records when it started asking.
    fn fake_round(
        origin_fetches: &Mutex<Vec<Duration>>,
        start: tokio::time::Instant,
        origin: RoundOrigin,
    ) -> tokio::time::Sleep {
        let github_round = Duration::from_mins(2);
        tokio::time::sleep(match origin {
            RoundOrigin::Fetch => {
                origin_fetches.lock().unwrap().push(start.elapsed());
                github_round
            }
            RoundOrigin::Skip => Duration::ZERO,
        })
    }

    /// Sends a status update every few milliseconds, faster than any settle period.
    async fn send_updates_until_closed(updates: mpsc::Sender<ViewerProjectStatusUpdate>) {
        let id = ProjectId::try_new("TST").unwrap();
        let update = || ViewerProjectStatusUpdate::Unavailable(id.clone());
        while updates.send(update()).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}
