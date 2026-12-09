use std::{
    collections::{HashMap, HashSet, hash_map::RandomState},
    hash::BuildHasher as _,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use attention::LongCommandTracker;
use mimux_application::{
    ports::{
        PushGateway,
        terminal_activity_client::{
            HostActivityClient, TerminalActivityClient, TerminalOutputEvent, TerminalOutputObserver,
        },
    },
    push_notifications::{
        list_push_targets::{self, ListPushTargets},
        send_attention_push::{self, SendAttentionPush},
    },
    terminal::inspect_terminal_activity::{self, InspectTerminalActivity},
};
use mimux_models::{
    PushTargets, RemoteHost, SessionName,
    agents::AgentStatuses,
    push_notifications::desk_presence::DeskPresence,
    terminal_activity::{
        TERMINAL_ACTIVITY_REMOTE_SESSIONS_MAX, TerminalActivitySession, TerminalActivitySnapshot,
        TerminalActivitySubscriptions, TerminalAttentionReason, TerminalAttentionVersion,
        TerminalPaneForegrounds, TerminalSessionActivities, TerminalSessionActivity,
        TerminalSessionScan,
    },
};
pub(crate) use push_gate::DeskPresenceReport;
use push_gate::{AttentionPushGate, ReadyPush};
use remote_hosts::RemoteActivity;
pub(crate) use remote_hosts::RemoteActivitySources;
use tokio::{
    sync::{Notify, OwnedSemaphorePermit, Semaphore, broadcast, mpsc, watch},
    task::{JoinHandle, JoinSet},
};
use tokio_util::sync::CancellationToken;

use crate::{agents::AgentAttention, retry_delay::RetryDelay, state::CommittedChange};

mod attention;
mod host_feed;
mod push_gate;
mod remote_hosts;

const SCAN_INTERVAL: Duration = Duration::from_secs(2);
const PUBLISH_INTERVAL: Duration = Duration::from_millis(100);
const SUBSCRIBERS_MAX: usize = 64;
/// Bounds the distinct sessions all subscribers follow, on this machine and other hosts.
const OBSERVERS_MAX: usize = 128;
const ATTENTION_EVENTS_QUEUE_MAX: usize = 64;
const AGENT_ATTENTION_QUEUE_MAX: usize = 64;
/// Bounds the attention raised on one worker that its observer has not applied yet.
const RAISED_ATTENTION_QUEUE_MAX: usize = 4;
/// How long a stopping monitor waits for its pushes in flight, including those it held, to go out.
const SENDS_DRAIN_MAX: Duration = Duration::from_secs(3);

// Snapshots report every subscribed session on another host.
const _: () = assert!(OBSERVERS_MAX <= TERMINAL_ACTIVITY_REMOTE_SESSIONS_MAX);

/// How a session's observer attaches and recovers.
#[derive(Clone, Copy)]
struct ObserverPolicy {
    ready_timeout: Duration,
    /// Observers of other hosts' sessions retry on their own, since a lost connection does not
    /// end the session; this machine's observers end, and the next scan restarts them.
    retry: Option<RetryDelay>,
}

impl ObserverPolicy {
    const LOCAL: Self = Self {
        ready_timeout: Duration::from_secs(1),
        retry: None,
    };
    /// Waits out the `ssh` connection setup, which the adapter bounds to ten seconds.
    const REMOTE: Self = Self {
        ready_timeout: Duration::from_secs(15),
        retry: Some(RetryDelay::new(
            Duration::from_secs(2),
            Duration::from_mins(1),
        )),
    };
}

#[derive(Clone)]
pub(crate) struct TerminalActivityMonitor {
    updates: watch::Sender<TerminalActivitySnapshot>,
    interests: watch::Sender<HashMap<u64, TerminalActivitySubscriptions>>,
    next_subscriber: Arc<AtomicU64>,
    admission: Arc<Semaphore>,
    agent_attention: mpsc::Sender<AgentAttention>,
    /// Taken by [`Self::run`], which applies agents' attention to their sessions' workers.
    agent_attention_inbox: Arc<std::sync::Mutex<Option<mpsc::Receiver<AgentAttention>>>>,
    /// The desk's latest presence, which holds pushes while the owner is active there.
    desk: watch::Sender<Option<DeskPresenceReport>>,
}

pub(crate) struct TerminalActivitySubscription {
    monitor: TerminalActivityMonitor,
    id: u64,
    _permit: OwnedSemaphorePermit,
}

pub(crate) struct AttentionPushDispatch<G> {
    /// This machine, which a notification's link names its session on.
    pub(crate) machine: mimux_models::MachineName,
    pub(crate) database: sqlx::SqlitePool,
    pub(crate) gateway: G,
    pub(crate) committed_changes: broadcast::Receiver<CommittedChange>,
    /// This machine's agents, whose answers end the pushes held for their sessions.
    pub(crate) local_agents: watch::Receiver<AgentStatuses>,
}

#[derive(Clone, Debug)]
struct AttentionEvent {
    session: SessionName,
    reason: TerminalAttentionReason,
}

/// Where session workers report what their observers saw.
#[derive(Clone)]
struct WorkerReports {
    /// Pushes cover this machine's sessions only, so other hosts' workers report no events.
    attention_events: Option<mpsc::Sender<AttentionEvent>>,
    /// This machine's panes report title updates here, so its scan publishes them soon; other
    /// hosts' titles come from their streams.
    title_updates: Option<Arc<Notify>>,
    /// Workers report each change of their attention version here, so the monitor publishes it.
    activity_changes: Arc<Notify>,
}

/// When the monitor next publishes what changed outside its loop. A change is due at the next
/// multiple of [`PUBLISH_INTERVAL`] since the monitor started, so subscribers hear of it as soon as
/// a timer of that period would tell them, and nothing is due while nothing changes.
struct PublishSchedule {
    started: tokio::time::Instant,
    due: Option<tokio::time::Instant>,
}

impl PublishSchedule {
    const fn new(started: tokio::time::Instant) -> Self {
        Self { started, due: None }
    }

    /// Records a change at `now`, which a publish already due carries too.
    fn changed(&mut self, now: tokio::time::Instant) {
        if self.due.is_some() {
            return;
        }
        let since_boundary =
            now.duration_since(self.started).as_nanos() % PUBLISH_INTERVAL.as_nanos();
        let since_boundary =
            Duration::from_nanos(u64::try_from(since_boundary).unwrap_or_default());
        self.due = Some(now + PUBLISH_INTERVAL.saturating_sub(since_boundary));
    }
}

impl TerminalActivitySubscription {
    pub(crate) fn set_sessions(&self, sessions: TerminalActivitySubscriptions) -> bool {
        let mut accepted = true;
        self.monitor.interests.send_if_modified(|interests| {
            let distinct: HashSet<_> = interests
                .iter()
                .filter(|(id, _)| **id != self.id)
                .flat_map(|(_, sessions)| sessions.sessions())
                .chain(sessions.sessions())
                .collect();
            if distinct.len() > OBSERVERS_MAX {
                accepted = false;
                return false;
            }
            if interests.get(&self.id) == Some(&sessions) {
                return false;
            }
            interests.insert(self.id, sessions);
            true
        });
        accepted
    }
}

impl Drop for TerminalActivitySubscription {
    fn drop(&mut self) {
        self.monitor.interests.send_modify(|interests| {
            interests.remove(&self.id);
        });
    }
}

struct AttentionWorker {
    cancellation: CancellationToken,
    task: JoinHandle<()>,
    version: watch::Receiver<Option<TerminalAttentionVersion>>,
    foregrounds: watch::Sender<TerminalPaneForegrounds>,
    /// Attention the session's agent raised, which advances its version like observed output.
    raised: mpsc::Sender<TerminalAttentionReason>,
}

impl AttentionWorker {
    fn update_foregrounds(&self, foregrounds: &TerminalPaneForegrounds) {
        self.foregrounds.send_if_modified(|current| {
            if current == foregrounds {
                return false;
            }
            current.clone_from(foregrounds);
            true
        });
    }
}

impl TerminalActivityMonitor {
    pub(crate) fn new() -> Self {
        let (agent_attention, inbox) = mpsc::channel(AGENT_ATTENTION_QUEUE_MAX);
        Self {
            updates: watch::channel(TerminalActivitySnapshot::Unavailable).0,
            interests: watch::channel(HashMap::new()).0,
            next_subscriber: Arc::new(AtomicU64::new(0)),
            admission: Arc::new(Semaphore::new(SUBSCRIBERS_MAX)),
            agent_attention,
            agent_attention_inbox: Arc::new(std::sync::Mutex::new(Some(inbox))),
            desk: watch::channel(None).0,
        }
    }

    /// Records whether the owner is active at this machine's desk now.
    pub(crate) fn report_desk_presence(&self, presence: DeskPresence) {
        self.desk.send_replace(Some(DeskPresenceReport::new(
            presence,
            tokio::time::Instant::now(),
        )));
    }

    /// Where agents raise attention on this machine's sessions.
    pub(crate) fn agent_attention(&self) -> mpsc::Sender<AgentAttention> {
        self.agent_attention.clone()
    }

    pub(crate) fn subscribe(
        &self,
    ) -> Option<(
        watch::Receiver<TerminalActivitySnapshot>,
        TerminalActivitySubscription,
    )> {
        let permit = self.admission.clone().try_acquire_owned().ok()?;
        let id = self.next_subscriber.fetch_add(1, Ordering::Relaxed);
        self.interests.send_modify(|interests| {
            interests.insert(id, TerminalActivitySubscriptions::default());
        });
        Some((
            self.updates.subscribe(),
            TerminalActivitySubscription {
                monitor: self.clone(),
                id,
                _permit: permit,
            },
        ))
    }

    /// Follows this machine's sessions through `client` and the subscribed sessions on configured
    /// hosts through `remote`.
    #[expect(
        clippy::too_many_lines,
        reason = "one select loop owns every worker, scan, publish, and push lifetime"
    )]
    pub(crate) async fn run<G, F, R>(
        self,
        client: impl TerminalActivityClient,
        remote: RemoteActivitySources<F>,
        mut push: AttentionPushDispatch<G>,
        cancellation: CancellationToken,
    ) where
        G: PushGateway + Clone,
        F: Fn(RemoteHost) -> R,
        R: HostActivityClient,
    {
        let client = Arc::new(client);
        let activity_changes = Arc::new(Notify::new());
        let mut remote = RemoteActivity::new(remote, Arc::clone(&activity_changes));
        let remote_scanned = remote.scanned.clone();
        let mut interests = self.interests.subscribe();
        let mut workers = HashMap::<TerminalActivitySession, AttentionWorker>::new();
        let mut available: Option<TerminalSessionScan> = None;
        let mut inspection_failed = false;
        let mut targets = load_push_targets(&push.database).await;
        let mut gate = AttentionPushGate::default();
        let mut desk = self.desk.subscribe();
        if let Some(report) = *desk.borrow_and_update() {
            gate.desk_reported(report);
        }
        let mut agents_followed = true;
        let mut sends = JoinSet::<(SessionName, Result<(), String>)>::new();
        let (attention_events, mut attention_inbox) =
            mpsc::channel::<AttentionEvent>(ATTENTION_EVENTS_QUEUE_MAX);
        let title_updates = Arc::new(Notify::new());
        let reports = WorkerReports {
            attention_events: Some(attention_events),
            title_updates: Some(Arc::clone(&title_updates)),
            activity_changes,
        };
        let mut titles_stale = false;
        let mut agent_attention = self
            .agent_attention_inbox
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let mut scanning = tokio::time::interval(SCAN_INTERVAL);
        let mut publishing = PublishSchedule::new(tokio::time::Instant::now());
        scanning.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let requested = !interests.borrow().is_empty() || !targets.is_empty();
            let discover = tokio::select! {
                () = cancellation.cancelled() => break,
                result = interests.changed() => {
                    if result.is_err() { break; }
                    let viewed = viewed_local_sessions(&interests.borrow_and_update());
                    gate.viewed(&viewed);
                    !interests.borrow().is_empty() && available.is_none()
                }
                change = push.committed_changes.recv() => {
                    match change {
                        Err(broadcast::error::RecvError::Closed) => break,
                        Ok(
                            CommittedChange::ProfileMembership(_)
                            | CommittedChange::ProfileSettings
                            | CommittedChange::ProjectTerminalTabs
                            | CommittedChange::SystemSettings
                            | CommittedChange::TerminalConfiguration,
                        ) => continue,
                        Ok(CommittedChange::ProjectCatalog | CommittedChange::PushSubscriptions)
                        | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    }
                    targets = tokio::select! {
                        () = cancellation.cancelled() => break,
                        targets = load_push_targets(&push.database) => targets,
                    };
                    !targets.is_empty() && available.is_none()
                }
                Some(event) = attention_inbox.recv() => {
                    let viewed = viewed_local_sessions(&interests.borrow());
                    let agent_waiting =
                        agents_waiting(&push.local_agents.borrow()).contains(&event.session);
                    let ready = gate.admit(
                        &event.session,
                        event.reason,
                        &targets,
                        &viewed,
                        agent_waiting,
                        tokio::time::Instant::now(),
                    );
                    spawn_pushes(&mut sends, &push, ready);
                    continue;
                }
                changed = desk.changed() => {
                    if changed.is_err() { break; }
                    if let Some(report) = *desk.borrow_and_update() {
                        gate.desk_reported(report);
                    }
                    spawn_pushes(&mut sends, &push, gate.release(tokio::time::Instant::now()));
                    continue;
                }
                changed = push.local_agents.changed(), if agents_followed => {
                    agents_followed = changed.is_ok();
                    let waiting = agents_waiting(&push.local_agents.borrow_and_update());
                    gate.agents_waiting(&waiting);
                    continue;
                }
                () = sleep_until_due(gate.next_release()) => {
                    spawn_pushes(&mut sends, &push, gate.release(tokio::time::Instant::now()));
                    continue;
                }
                Some(attention) = receive_agent_attention(agent_attention.as_mut()) => {
                    let worker = TerminalActivitySession::try_from(attention.session)
                        .ok()
                        .and_then(|session| workers.get(&session));
                    if let Some(worker) = worker {
                        let _ = worker.raised.try_send(attention.reason);
                    }
                    continue;
                }
                Some(finished) = sends.join_next(), if !sends.is_empty() => {
                    match finished {
                        Ok((session, Err(error))) => {
                            tracing::warn!(%session, %error, "push delivery failed");
                        }
                        Err(error) => tracing::error!(%error, "push delivery task failed"),
                        Ok((_, Ok(()))) => {}
                    }
                    continue;
                }
                () = title_updates.notified() => {
                    titles_stale = true;
                    publishing.changed(tokio::time::Instant::now());
                    continue;
                }
                () = reports.activity_changes.notified() => {
                    publishing.changed(tokio::time::Instant::now());
                    continue;
                }
                () = remote_scanned.notified() => false,
                () = remote.listings_changed() => false,
                _ = scanning.tick(), if requested => true,
                () = sleep_until_due(publishing.due), if requested => {
                    publishing.due = None;
                    if std::mem::take(&mut titles_stale) {
                        true
                    } else {
                        self.publish(available.as_ref(), &workers, &remote);
                        continue;
                    }
                }
            };
            if interests.borrow().is_empty() && targets.is_empty() {
                stop_workers(workers.drain().map(|(_, worker)| worker)).await;
                remote.stop().await;
                available = None;
                gate.clear();
                self.publish(None, &workers, &remote);
                continue;
            }
            if discover {
                available = tokio::select! {
                    () = cancellation.cancelled() => break,
                    result = scan_sessions(&*client, &mut inspection_failed) => result,
                };
                scanning.reset();
            }
            let live: Option<HashSet<_>> = available.as_ref().map(|sessions| {
                sessions
                    .session_names()
                    .map(|name| name.as_session_name().clone())
                    .collect()
            });
            let subscribed: HashSet<TerminalActivitySession> = interests
                .borrow()
                .values()
                .flat_map(|sessions| sessions.sessions().iter().cloned())
                .collect();
            remote
                .sync_scanners(subscribed.iter().filter_map(TerminalActivitySession::host))
                .await;
            let desired: HashSet<TerminalActivitySession> = subscribed
                .into_iter()
                .filter(|session| session.host().is_none() || remote.lists(session))
                .chain(pushed_sessions(available.as_ref(), &targets))
                .collect();
            let removed: Vec<_> = workers
                .iter()
                .filter(|(session, worker)| {
                    !desired.contains(*session)
                        || (session.host().is_none()
                            && (live
                                .as_ref()
                                .is_some_and(|live| !live.contains(session.name()))
                                || (discover && worker.task.is_finished())))
                })
                .map(|(session, _)| session.clone())
                .collect();
            for session in removed.iter().filter(|session| session.host().is_none()) {
                spawn_pushes(&mut sends, &push, gate.forget(session.name()));
            }
            stop_workers(
                removed
                    .into_iter()
                    .filter_map(|session| workers.remove(&session)),
            )
            .await;
            remote.follow_sessions(
                &desired,
                interests
                    .borrow()
                    .values()
                    .filter_map(TerminalActivitySubscriptions::viewed),
            );
            sync_workers(
                &mut workers,
                &desired,
                available.as_ref(),
                &remote,
                &client,
                &reports,
            );
            self.publish(available.as_ref(), &workers, &remote);
        }
        spawn_pushes(&mut sends, &push, gate.release_all());
        let drained = tokio::time::timeout(SENDS_DRAIN_MAX, async {
            while sends.join_next().await.is_some() {}
        })
        .await;
        if drained.is_err() {
            tracing::warn!(
                pending = sends.len(),
                "pushes did not go out before the server stopped"
            );
        }
        sends.shutdown().await;
        stop_workers(workers.into_values()).await;
        remote.stop().await;
    }

    /// Reports every session on this machine and the observed sessions on other hosts, or that
    /// activity is unavailable while this machine's sessions are unknown.
    fn publish<F, R>(
        &self,
        available: Option<&TerminalSessionScan>,
        workers: &HashMap<TerminalActivitySession, AttentionWorker>,
        remote: &RemoteActivity<F>,
    ) where
        F: Fn(RemoteHost) -> R,
        R: HostActivityClient,
    {
        let attention = |session: &TerminalActivitySession| {
            workers
                .get(session)
                .and_then(|worker| *worker.version.borrow())
        };
        let snapshot = available
            .and_then(|available| {
                let local = available.session_names().map(|name| {
                    let session = TerminalActivitySession::local(name.clone());
                    let activity = TerminalSessionActivity {
                        attention: attention(&session),
                        title: available.title(name.as_session_name()).cloned(),
                        tool: available.tool(name.as_session_name()),
                    };
                    (session, activity)
                });
                let remote = workers
                    .keys()
                    .filter(|session| session.host().is_some())
                    .map(|session| {
                        let activity = TerminalSessionActivity {
                            attention: attention(session),
                            title: remote.title(session),
                            tool: remote.tool(session),
                        };
                        (session.clone(), activity)
                    });
                TerminalSessionActivities::try_new(local.chain(remote)).ok()
            })
            .map_or(
                TerminalActivitySnapshot::Unavailable,
                TerminalActivitySnapshot::Known,
            );
        self.updates.send_if_modified(|previous| {
            if *previous == snapshot {
                return false;
            }
            *previous = snapshot;
            true
        });
    }
}

/// The sessions on this machine that subscribers show, which push delivery skips.
fn viewed_local_sessions(
    interests: &HashMap<u64, TerminalActivitySubscriptions>,
) -> Vec<SessionName> {
    interests
        .values()
        .filter_map(TerminalActivitySubscriptions::viewed)
        .filter(|session| session.host().is_none())
        .map(|session| session.name().clone())
        .collect()
}

/// This machine's sessions whose agents need the owner.
fn agents_waiting(agents: &AgentStatuses) -> HashSet<SessionName> {
    agents
        .as_slice()
        .iter()
        .filter(|agent| agent.activity.needs_owner())
        .map(|agent| agent.session.clone())
        .collect()
}

/// Waits until `due`, or forever while nothing is.
async fn sleep_until_due(due: Option<tokio::time::Instant>) {
    match due {
        Some(due) => tokio::time::sleep_until(due).await,
        None => std::future::pending().await,
    }
}

/// Sends each of `ready` in the background.
fn spawn_pushes<G: PushGateway + Clone>(
    sends: &mut JoinSet<(SessionName, Result<(), String>)>,
    push: &AttentionPushDispatch<G>,
    ready: impl IntoIterator<Item = ReadyPush>,
) {
    for ready in ready {
        sends.spawn(deliver_attention_push(
            push.database.clone(),
            push.gateway.clone(),
            SendAttentionPush {
                project: ready.project,
                machine: push.machine.clone(),
                session: ready.session,
                reason: ready.reason,
            },
        ));
    }
}

/// This machine's sessions in projects that push attention, which need observers without
/// subscribers.
fn pushed_sessions<'a>(
    available: Option<&'a TerminalSessionScan>,
    targets: &'a PushTargets,
) -> impl Iterator<Item = TerminalActivitySession> + 'a {
    available
        .into_iter()
        .flat_map(TerminalSessionScan::session_names)
        .filter(|name| {
            targets
                .project_for_session(name.as_session_name())
                .is_some()
        })
        .cloned()
        .map(TerminalActivitySession::local)
}

/// Starts a worker for each desired session its host's latest scan lists, and passes every
/// worker its session's current foregrounds.
fn sync_workers<F, R>(
    workers: &mut HashMap<TerminalActivitySession, AttentionWorker>,
    desired: &HashSet<TerminalActivitySession>,
    available: Option<&TerminalSessionScan>,
    remote: &RemoteActivity<F>,
    client: &Arc<impl TerminalActivityClient>,
    reports: &WorkerReports,
) where
    F: Fn(RemoteHost) -> R,
    R: HostActivityClient,
{
    for session in desired {
        match session.host() {
            None => {
                let Some(foregrounds) =
                    available.and_then(|available| available.foregrounds(session.name()))
                else {
                    continue;
                };
                workers
                    .entry(session.clone())
                    .or_insert_with(|| {
                        start_worker(
                            client.clone(),
                            session.clone(),
                            foregrounds.clone(),
                            reports.clone(),
                            ObserverPolicy::LOCAL,
                        )
                    })
                    .update_foregrounds(foregrounds);
            }
            Some(host) => {
                let Some(scanner) = remote.scanner(host) else {
                    continue;
                };
                let Some(foregrounds) = scanner
                    .latest()
                    .and_then(|scan| scan.foregrounds(session.name()))
                else {
                    continue;
                };
                workers
                    .entry(session.clone())
                    .or_insert_with(|| {
                        start_worker(
                            scanner.client.clone(),
                            session.clone(),
                            foregrounds.clone(),
                            WorkerReports {
                                attention_events: None,
                                title_updates: None,
                                activity_changes: Arc::clone(&reports.activity_changes),
                            },
                            ObserverPolicy::REMOTE,
                        )
                    })
                    .update_foregrounds(foregrounds);
            }
        }
    }
}

/// The next attention an agent raised, or never once the run has no inbox.
async fn receive_agent_attention(
    inbox: Option<&mut mpsc::Receiver<AgentAttention>>,
) -> Option<AgentAttention> {
    match inbox {
        Some(inbox) => inbox.recv().await,
        None => std::future::pending().await,
    }
}

async fn load_push_targets(database: &sqlx::SqlitePool) -> PushTargets {
    let targets = match database.acquire().await {
        Ok(mut connection) => list_push_targets::execute(ListPushTargets, &mut connection)
            .await
            .map_err(|error| error.to_string()),
        Err(error) => Err(error.to_string()),
    };
    targets.unwrap_or_else(|error| {
        tracing::warn!(%error, "listing push notification projects failed");
        PushTargets::default()
    })
}

async fn deliver_attention_push(
    database: sqlx::SqlitePool,
    gateway: impl PushGateway,
    command: SendAttentionPush,
) -> (SessionName, Result<(), String>) {
    let session = command.session.clone();
    let result = match database.acquire().await {
        Ok(mut connection) => send_attention_push::execute(command, &mut connection, &gateway)
            .await
            .map(|_| ())
            .map_err(|error| error.to_string()),
        Err(error) => Err(error.to_string()),
    };
    (session, result)
}

async fn scan_sessions(
    client: &impl TerminalActivityClient,
    inspection_failed: &mut bool,
) -> Option<TerminalSessionScan> {
    let result = inspect_terminal_activity::execute(InspectTerminalActivity, client).await;
    if let Err(error) = &result
        && !*inspection_failed
    {
        tracing::warn!(%error, "terminal activity inspection failed");
    }
    *inspection_failed = result.is_err();
    result.ok()
}

fn start_worker(
    client: Arc<impl TerminalActivityClient>,
    session: TerminalActivitySession,
    foregrounds: TerminalPaneForegrounds,
    reports: WorkerReports,
    policy: ObserverPolicy,
) -> AttentionWorker {
    let cancellation = CancellationToken::new();
    let cancelled = cancellation.clone();
    let (updates, version) = watch::channel(None);
    let (foregrounds, mut foreground_updates) = watch::channel(foregrounds);
    let (raised, mut raised_reasons) = mpsc::channel(RAISED_ATTENTION_QUEUE_MAX);
    let task = tokio::spawn(async move {
        let mut retry = policy.retry;
        loop {
            let ready = observe_attention(
                &*client,
                &session,
                policy.ready_timeout,
                WorkerInputs {
                    foreground_updates: &mut foreground_updates,
                    raised: &mut raised_reasons,
                },
                &updates,
                &cancelled,
                &reports,
            )
            .await;
            let Some(retry) = retry.as_mut() else {
                return;
            };
            tokio::select! {
                () = cancelled.cancelled() => return,
                () = tokio::time::sleep(retry.after(ready)) => {}
            }
        }
    });
    AttentionWorker {
        cancellation,
        task,
        version,
        foregrounds,
        raised,
    }
}

/// Follows one observer of the session until it fails or the worker stops, and reports whether
/// it became ready. Each ready observer starts a new attention generation.
async fn observe_attention(
    client: &impl TerminalActivityClient,
    session: &TerminalActivitySession,
    ready_timeout: Duration,
    inputs: WorkerInputs<'_>,
    updates: &watch::Sender<Option<TerminalAttentionVersion>>,
    cancelled: &CancellationToken,
    reports: &WorkerReports,
) -> bool {
    let Ok(mut observer) = client.observe_output(session.name()) else {
        return false;
    };
    let ready = tokio::select! {
        () = cancelled.cancelled() => false,
        result = tokio::time::timeout(ready_timeout, observer.next_event()) => {
            matches!(result, Ok(Ok(TerminalOutputEvent::Ready)))
        }
    };
    if ready {
        let initial = TerminalAttentionVersion::new(RandomState::new().hash_one(session), 0);
        track_attention(
            &mut observer,
            inputs,
            updates,
            cancelled,
            initial,
            session,
            reports,
        )
        .await;
        report_attention(updates, reports, None);
    }
    observer.shutdown().await;
    ready
}

/// What a worker hears besides its observer: its session's foregrounds and its agent's attention.
struct WorkerInputs<'a> {
    foreground_updates: &'a mut watch::Receiver<TerminalPaneForegrounds>,
    raised: &'a mut mpsc::Receiver<TerminalAttentionReason>,
}

async fn track_attention(
    observer: &mut impl TerminalOutputObserver,
    inputs: WorkerInputs<'_>,
    updates: &watch::Sender<Option<TerminalAttentionVersion>>,
    cancelled: &CancellationToken,
    initial: TerminalAttentionVersion,
    session: &TerminalActivitySession,
    reports: &WorkerReports,
) {
    let mut current = initial;
    report_attention(updates, reports, Some(current));
    let WorkerInputs {
        foreground_updates,
        raised,
    } = inputs;
    // Such an observer's events already carry long commands and agents, or leave them out.
    let counts_every_attention = observer.counts_every_attention();
    let mut commands = (!counts_every_attention).then(|| {
        LongCommandTracker::new(
            &foreground_updates.borrow_and_update(),
            std::time::Instant::now(),
        )
    });
    loop {
        // `None` advances the version for attention the session's host counted, without a reason.
        let reasons: Vec<Option<TerminalAttentionReason>> = tokio::select! {
            () = cancelled.cancelled() => break,
            event = observer.next_event() => match event {
                Ok(TerminalOutputEvent::Bell) => vec![Some(TerminalAttentionReason::Bell)],
                Ok(TerminalOutputEvent::Notification(notification)) => {
                    vec![Some(TerminalAttentionReason::Notification(notification))]
                }
                Ok(TerminalOutputEvent::HostAttention) => vec![None],
                Ok(TerminalOutputEvent::ProgramAttention(notice)) => {
                    vec![Some(TerminalAttentionReason::Notification(notice))]
                }
                Ok(TerminalOutputEvent::TitleSet) => {
                    if let Some(title_updates) = &reports.title_updates {
                        title_updates.notify_one();
                    }
                    Vec::new()
                }
                Ok(TerminalOutputEvent::Ready) | Err(_) => break,
            },
            Some(reason) = raised.recv() => {
                if counts_every_attention { Vec::new() } else { vec![Some(reason)] }
            }
            changed = foreground_updates.changed() => {
                if changed.is_err() { break; }
                let foregrounds = foreground_updates.borrow_and_update();
                commands.as_mut().map_or_else(Vec::new, |commands| {
                    commands
                        .observe(&foregrounds, std::time::Instant::now())
                        .into_iter()
                        .map(Some)
                        .collect()
                })
            }
        };
        for reason in reasons {
            let Some(next) = current.next() else {
                return;
            };
            current = next;
            report_attention(updates, reports, Some(current));
            if let (Some(events), Some(reason)) = (&reports.attention_events, reason) {
                let _ = events.try_send(AttentionEvent {
                    session: session.name().clone(),
                    reason,
                });
            }
        }
    }
}

/// Sets a worker's attention version and has the monitor publish it.
fn report_attention(
    updates: &watch::Sender<Option<TerminalAttentionVersion>>,
    reports: &WorkerReports,
    version: Option<TerminalAttentionVersion>,
) {
    updates.send_replace(version);
    reports.activity_changes.notify_one();
}

async fn stop_workers(workers: impl Iterator<Item = AttentionWorker>) {
    let mut stopping = JoinSet::new();
    for worker in workers {
        worker.cancellation.cancel();
        stopping.spawn(async move {
            let _ = worker.task.await;
        });
    }
    while stopping.join_next().await.is_some() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_due_at_the_next_publish_interval_since_the_start_and_nothing_before_one() {
        let started = tokio::time::Instant::now();
        let mut publishing = PublishSchedule::new(started);
        assert_eq!(publishing.due, None);

        publishing.changed(started + PUBLISH_INTERVAL * 2 + PUBLISH_INTERVAL / 3);

        assert_eq!(publishing.due, Some(started + PUBLISH_INTERVAL * 3));
    }

    #[test]
    fn changes_share_the_publish_already_due_and_later_ones_wait_for_their_own() {
        let started = tokio::time::Instant::now();
        let mut publishing = PublishSchedule::new(started);
        publishing.changed(started + PUBLISH_INTERVAL / 4);

        publishing.changed(started + PUBLISH_INTERVAL / 2);
        assert_eq!(publishing.due, Some(started + PUBLISH_INTERVAL));

        publishing.due = None;
        publishing.changed(started + PUBLISH_INTERVAL);
        assert_eq!(publishing.due, Some(started + PUBLISH_INTERVAL * 2));
    }
}
