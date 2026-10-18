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
            TerminalActivityClient, TerminalOutputEvent, TerminalOutputObserver,
        },
    },
    profile_terminal_tabs::close_ended_terminal_tabs::{self, CloseEndedTerminalTabs},
    push_notifications::{
        list_push_targets::{self, ListPushTargets},
        send_attention_push::{self, SendAttentionPush},
    },
    terminal::inspect_terminal_activity::{self, InspectTerminalActivity},
};
use mimux_models::{
    PushTargets, SessionName,
    terminal_activity::{
        TerminalActivitySnapshot, TerminalActivitySubscriptions, TerminalAttentionReason,
        TerminalAttentionVersion, TerminalPaneForegrounds, TerminalSessionActivities,
        TerminalSessionActivity, TerminalSessionScan,
    },
};
use push_gate::AttentionPushGate;
use tokio::{
    sync::{Notify, OwnedSemaphorePermit, Semaphore, broadcast, mpsc, watch},
    task::{JoinHandle, JoinSet},
};
use tokio_util::sync::CancellationToken;

use crate::state::{CommittedChange, CommittedChanges};

mod attention;
mod push_gate;

const SCAN_INTERVAL: Duration = Duration::from_secs(2);
const PUBLISH_INTERVAL: Duration = Duration::from_millis(100);
const SUBSCRIBERS_MAX: usize = 64;
const OBSERVERS_MAX: usize = 128;
const ATTENTION_EVENTS_QUEUE_MAX: usize = 64;

#[derive(Clone)]
pub(crate) struct TerminalActivityMonitor {
    updates: watch::Sender<TerminalActivitySnapshot>,
    interests: watch::Sender<HashMap<u64, TerminalActivitySubscriptions>>,
    next_subscriber: Arc<AtomicU64>,
    admission: Arc<Semaphore>,
}

pub(crate) struct TerminalActivitySubscription {
    monitor: TerminalActivityMonitor,
    id: u64,
    _permit: OwnedSemaphorePermit,
}

pub(crate) struct AttentionPushDispatch<G> {
    pub(crate) database: sqlx::SqlitePool,
    pub(crate) gateway: G,
    pub(crate) committed_changes: broadcast::Receiver<CommittedChange>,
}

/// Closes saved tabs whose indexed sessions ended, so tabs cannot outlive their workstreams.
pub(crate) struct EndedTabCleanup {
    pub(crate) database: sqlx::SqlitePool,
    pub(crate) committed_changes: CommittedChanges,
}

impl EndedTabCleanup {
    async fn close_ended_tabs(&self, client: &impl TerminalActivityClient) {
        match close_ended_terminal_tabs::execute(CloseEndedTerminalTabs, &self.database, client)
            .await
        {
            Ok(true) => self
                .committed_changes
                .publish(CommittedChange::ProjectTerminalTabs),
            Ok(false) => {}
            Err(error) => tracing::warn!(%error, "closing ended terminal tabs failed"),
        }
    }
}

#[derive(Clone, Debug)]
struct AttentionEvent {
    session: SessionName,
    reason: TerminalAttentionReason,
}

/// Where session workers report what their observers saw.
#[derive(Clone)]
struct WorkerReports {
    attention_events: mpsc::Sender<AttentionEvent>,
    /// Observed panes report their title updates here, so the next publish rescans their titles
    /// instead of waiting for the periodic scan.
    title_updates: Arc<Notify>,
}

impl TerminalActivitySubscription {
    pub(crate) fn set_sessions(&self, sessions: TerminalActivitySubscriptions) -> bool {
        let mut accepted = true;
        self.monitor.interests.send_if_modified(|interests| {
            let names: HashSet<_> = interests
                .iter()
                .filter(|(id, _)| **id != self.id)
                .flat_map(|(_, sessions)| sessions.names())
                .chain(sessions.names())
                .collect();
            if names.len() > OBSERVERS_MAX {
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
        Self {
            updates: watch::channel(TerminalActivitySnapshot::Unavailable).0,
            interests: watch::channel(HashMap::new()).0,
            next_subscriber: Arc::new(AtomicU64::new(0)),
            admission: Arc::new(Semaphore::new(SUBSCRIBERS_MAX)),
        }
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

    #[expect(
        clippy::too_many_lines,
        reason = "one select loop owns every worker, scan, publish, and push lifetime"
    )]
    pub(crate) async fn run<G: PushGateway + Clone>(
        self,
        client: impl TerminalActivityClient,
        mut push: AttentionPushDispatch<G>,
        ended_tabs: EndedTabCleanup,
        cancellation: CancellationToken,
    ) {
        let client = Arc::new(client);
        let mut interests = self.interests.subscribe();
        let mut workers = HashMap::<SessionName, AttentionWorker>::new();
        let mut available: Option<TerminalSessionScan> = None;
        let mut previously_live: Option<HashSet<SessionName>> = None;
        let mut inspection_failed = false;
        let mut targets = load_push_targets(&push.database).await;
        let mut gate = AttentionPushGate::default();
        let mut sends = JoinSet::<(SessionName, Result<(), String>)>::new();
        let (attention_events, mut attention_inbox) =
            mpsc::channel::<AttentionEvent>(ATTENTION_EVENTS_QUEUE_MAX);
        let reports = WorkerReports {
            attention_events,
            title_updates: Arc::new(Notify::new()),
        };
        let mut titles_stale = false;
        let mut scanning = tokio::time::interval(SCAN_INTERVAL);
        let mut publishing = tokio::time::interval(PUBLISH_INTERVAL);
        scanning.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        publishing.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let requested = !interests.borrow().is_empty() || !targets.is_empty();
            let discover = tokio::select! {
                () = cancellation.cancelled() => break,
                result = interests.changed() => {
                    if result.is_err() { break; }
                    let viewed: Vec<_> = interests
                        .borrow_and_update()
                        .values()
                        .filter_map(|sessions| sessions.viewed().map(|name| name.as_session_name().clone()))
                        .collect();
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
                    let viewed: Vec<_> = interests
                        .borrow()
                        .values()
                        .filter_map(|sessions| sessions.viewed().map(|name| name.as_session_name().clone()))
                        .collect();
                    if let Some(project) = gate.admit(&event.session, &targets, &viewed) {
                        sends.spawn(deliver_attention_push(
                            push.database.clone(),
                            push.gateway.clone(),
                            SendAttentionPush {
                                project: project.clone(),
                                session: event.session,
                                reason: event.reason,
                            },
                        ));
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
                () = reports.title_updates.notified() => {
                    titles_stale = true;
                    continue;
                }
                _ = scanning.tick(), if requested => true,
                _ = publishing.tick(), if requested => {
                    if std::mem::take(&mut titles_stale) {
                        true
                    } else {
                        self.publish(available.as_ref(), &workers);
                        continue;
                    }
                }
            };
            if interests.borrow().is_empty() && targets.is_empty() {
                stop_workers(workers.drain().map(|(_, worker)| worker)).await;
                available = None;
                previously_live = None;
                gate.clear();
                self.publish(None, &workers);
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
            let scanned_live = live.as_ref().filter(|_| discover);
            let sessions_ended = scanned_live
                .is_some_and(|live| sessions_ended_since(previously_live.as_ref(), live));
            if let Some(live) = scanned_live {
                previously_live = Some(live.clone());
            }
            if sessions_ended {
                tokio::select! {
                    () = cancellation.cancelled() => break,
                    () = ended_tabs.close_ended_tabs(&*client) => {}
                }
            }
            let pushed = live
                .iter()
                .flatten()
                .filter(|name| targets.project_for_session(name).is_some())
                .cloned();
            let desired: HashSet<SessionName> = interests
                .borrow()
                .values()
                .flat_map(|sessions| {
                    sessions
                        .names()
                        .iter()
                        .map(|name| name.as_session_name().clone())
                })
                .chain(pushed)
                .collect();
            let removed: Vec<_> = workers
                .keys()
                .filter(|name| {
                    !desired.contains(*name)
                        || live.as_ref().is_some_and(|live| !live.contains(*name))
                        || (discover && workers[*name].task.is_finished())
                })
                .cloned()
                .collect();
            for name in &removed {
                gate.forget(name);
            }
            stop_workers(removed.into_iter().filter_map(|name| workers.remove(&name))).await;
            sync_workers(
                &mut workers,
                &desired,
                available.as_ref(),
                &client,
                &reports,
            );
            self.publish(available.as_ref(), &workers);
        }
        sends.shutdown().await;
        stop_workers(workers.into_values()).await;
    }

    fn publish(
        &self,
        available: Option<&TerminalSessionScan>,
        workers: &HashMap<SessionName, AttentionWorker>,
    ) {
        let snapshot = available
            .and_then(|available| {
                TerminalSessionActivities::try_new(available.session_names().map(|name| {
                    let session = name.as_session_name();
                    let activity = TerminalSessionActivity {
                        attention: workers
                            .get(session)
                            .and_then(|worker| *worker.version.borrow()),
                        title: available.title(session).cloned(),
                    };
                    (name.clone(), activity)
                }))
                .ok()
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

/// A first scan counts as ending sessions, since they could have ended while nothing scanned.
fn sessions_ended_since(
    previously_live: Option<&HashSet<SessionName>>,
    live: &HashSet<SessionName>,
) -> bool {
    previously_live.is_none_or(|previous| previous.iter().any(|name| !live.contains(name)))
}

fn sync_workers(
    workers: &mut HashMap<SessionName, AttentionWorker>,
    desired: &HashSet<SessionName>,
    available: Option<&TerminalSessionScan>,
    client: &Arc<impl TerminalActivityClient>,
    reports: &WorkerReports,
) {
    for (name, foregrounds) in desired.iter().filter_map(|name| {
        available
            .and_then(|available| available.foregrounds(name))
            .map(|foregrounds| (name, foregrounds))
    }) {
        workers
            .entry(name.clone())
            .or_insert_with(|| {
                start_worker(
                    client.clone(),
                    name.clone(),
                    foregrounds.clone(),
                    reports.clone(),
                )
            })
            .update_foregrounds(foregrounds);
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
    name: SessionName,
    foregrounds: TerminalPaneForegrounds,
    reports: WorkerReports,
) -> AttentionWorker {
    let cancellation = CancellationToken::new();
    let cancelled = cancellation.clone();
    let (updates, version) = watch::channel(None);
    let (foregrounds, foreground_updates) = watch::channel(foregrounds);
    let task = tokio::spawn(async move {
        let Ok(mut observer) = client.observe_output(&name) else {
            return;
        };
        let ready = tokio::select! {
            () = cancelled.cancelled() => false,
            result = tokio::time::timeout(Duration::from_secs(1), observer.next_event()) => {
                matches!(result, Ok(Ok(TerminalOutputEvent::Ready)))
            }
        };
        if ready {
            let initial = TerminalAttentionVersion::new(RandomState::new().hash_one(&name), 0);
            track_attention(
                &mut observer,
                foreground_updates,
                &updates,
                &cancelled,
                initial,
                &name,
                &reports,
            )
            .await;
            updates.send_replace(None);
        }
        observer.shutdown().await;
    });
    AttentionWorker {
        cancellation,
        task,
        version,
        foregrounds,
    }
}

async fn track_attention(
    observer: &mut impl TerminalOutputObserver,
    mut foreground_updates: watch::Receiver<TerminalPaneForegrounds>,
    updates: &watch::Sender<Option<TerminalAttentionVersion>>,
    cancelled: &CancellationToken,
    initial: TerminalAttentionVersion,
    name: &SessionName,
    reports: &WorkerReports,
) {
    let mut current = initial;
    updates.send_replace(Some(current));
    let mut commands = LongCommandTracker::new(
        &foreground_updates.borrow_and_update(),
        std::time::Instant::now(),
    );
    loop {
        let reasons = tokio::select! {
            () = cancelled.cancelled() => break,
            event = observer.next_event() => match event {
                Ok(TerminalOutputEvent::Bell) => vec![TerminalAttentionReason::Bell],
                Ok(TerminalOutputEvent::Notification(notification)) => {
                    vec![TerminalAttentionReason::Notification(notification)]
                }
                Ok(TerminalOutputEvent::TitleSet) => {
                    reports.title_updates.notify_one();
                    Vec::new()
                }
                Ok(TerminalOutputEvent::Ready) | Err(_) => break,
            },
            changed = foreground_updates.changed() => {
                if changed.is_err() { break; }
                commands.observe(
                    &foreground_updates.borrow_and_update(),
                    std::time::Instant::now(),
                )
            }
        };
        for reason in reasons {
            let Some(next) = current.next() else {
                return;
            };
            current = next;
            updates.send_replace(Some(current));
            let _ = reports.attention_events.try_send(AttentionEvent {
                session: name.clone(),
                reason,
            });
        }
    }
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
