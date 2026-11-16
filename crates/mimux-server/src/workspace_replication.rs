//! Replicates the workspace with the joined peers: follows the store's change sequence, which the
//! streams to peers serve, and pulls each joined peer's records over SSH, applying them through
//! the stores and announcing what changed so open clients refresh in place.

use std::{
    collections::{BTreeMap, HashMap},
    future::Future,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use mimux_application::workspace::{
    apply_workspace_records::{self, ApplyWorkspaceRecords},
    get_workspace_peers::{self, GetWorkspacePeers},
    get_workspace_store::{self, GetWorkspaceStore},
    retry_parked_workspace_records::{self, RetryParkedWorkspaceRecords},
};
use mimux_infra::ssh::{SshWorkspaceObserver, WorkspaceWatchEnd};
use mimux_models::{
    MachineName, RemoteHost,
    connections::{HttpsConnectionOrigin, TailscaleAccess},
    workspace::{
        WorkspaceAnnouncement, WorkspacePeerState, WorkspaceRecordKind, WorkspaceSyncRevision,
    },
};
use mimux_wire::pb;
use prost::Message as _;
use tokio::sync::{Notify, broadcast, watch};
use tokio_util::sync::CancellationToken;

mod joining;

pub(crate) use joining::JoinError;

use crate::{
    connections::ConnectionSecurity,
    retry_delay::RetryDelay,
    state::{AppState, CommittedChange},
};

/// How often the store is read for changes no committed change announced, such as the CLI's or
/// another process's writes.
const STORE_POLL_INTERVAL: Duration = Duration::from_secs(5);
/// How often the joined peers are read again, beside the joins and leaves this server makes.
const PEERS_POLL_INTERVAL: Duration = Duration::from_mins(1);
/// How often parked records are tried again while any wait, beside each change here, since one
/// may wait for this box's clock.
const PARKED_RETRY_INTERVAL: Duration = Duration::from_secs(30);
/// How often this box reads the Tailscale origin it announces to peers while it has any, beside
/// the changes its own Tailscale requests report.
const ANNOUNCED_ORIGIN_CHECK_INTERVAL: Duration = Duration::from_mins(10);
/// Bounds reading this box's Tailscale origin, which runs the CLI.
const ANNOUNCED_ORIGIN_CHECK_TIMEOUT: Duration = Duration::from_secs(10);
const RETRY_DELAY_MIN: Duration = Duration::from_secs(2);
const RETRY_DELAY_MAX: Duration = Duration::from_mins(2);

#[derive(Clone)]
pub(crate) struct WorkspaceReplication(Arc<Inner>);

/// Each observed peer's stop token and task.
type Observers = HashMap<MachineName, (CancellationToken, tokio::task::JoinHandle<()>)>;

struct Inner {
    committed: watch::Sender<WorkspaceSyncRevision>,
    /// How this box replicates each peer it observes now.
    peers: Mutex<BTreeMap<MachineName, WorkspacePeerState>>,
    /// Wakes the observers' owner when a join or leave changes the peers.
    peers_changed: Notify,
    /// Wakes every observer waiting out a retry.
    syncs: watch::Sender<()>,
    /// Whether records may wait parked, which starts true so the first retry follows startup.
    parked_waiting: AtomicBool,
    /// Where each peer last announced it serves the app.
    peer_origins: Mutex<BTreeMap<MachineName, HttpsConnectionOrigin>>,
    /// Where this box serves the app, which its record streams announce.
    announced_origin: Mutex<Option<HttpsConnectionOrigin>>,
}

impl Default for WorkspaceReplication {
    fn default() -> Self {
        Self(Arc::new(Inner {
            committed: watch::Sender::new(WorkspaceSyncRevision::default()),
            peers: Mutex::new(BTreeMap::new()),
            peers_changed: Notify::new(),
            syncs: watch::Sender::new(()),
            parked_waiting: AtomicBool::new(true),
            peer_origins: Mutex::new(BTreeMap::new()),
            announced_origin: Mutex::new(None),
        }))
    }
}

pub(crate) fn now_unix_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

impl WorkspaceReplication {
    /// The last revision the store was seen to commit, which only moves forward.
    pub(crate) fn committed(&self) -> watch::Receiver<WorkspaceSyncRevision> {
        self.0.committed.subscribe()
    }

    /// Records that the store committed through `sync_rev`, waking the streams behind it.
    pub(crate) fn observe(&self, sync_rev: WorkspaceSyncRevision) {
        self.0.committed.send_if_modified(|held| {
            let advanced = sync_rev > *held;
            if advanced {
                *held = sync_rev;
            }
            advanced
        });
    }

    /// How this box replicates each peer it observes, by name.
    pub(crate) fn peer_states(&self) -> BTreeMap<MachineName, WorkspacePeerState> {
        self.lock_peers().clone()
    }

    /// The peers this box observes, each with where it last announced it serves the app, which
    /// serve the same workspace as this box.
    pub(crate) fn gateways(&self) -> Vec<(MachineName, Option<HttpsConnectionOrigin>)> {
        let origins = self
            .0
            .peer_origins
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        self.lock_peers()
            .keys()
            .map(|peer| (peer.clone(), origins.get(peer).cloned()))
            .collect()
    }

    /// Where this box serves the app, as its record streams announce it.
    pub(crate) fn announced_origin(&self) -> Option<HttpsConnectionOrigin> {
        self.0
            .announced_origin
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Records where this box serves the app from its Tailscale access; an unavailable or
    /// conflicting access says nothing about the mapping and keeps what was known.
    pub(crate) fn note_tailscale_access(&self, access: &TailscaleAccess) {
        let origin = match access {
            TailscaleAccess::Enabled(origin) => Some(origin.clone()),
            TailscaleAccess::Available => None,
            TailscaleAccess::Conflict(_) | TailscaleAccess::Unavailable(_) => return,
        };
        *self
            .0
            .announced_origin
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = origin;
    }

    fn record_peer_origin(&self, peer: &MachineName, origin: Option<HttpsConnectionOrigin>) {
        let mut origins = self
            .0
            .peer_origins
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match origin {
            Some(origin) => origins.insert(peer.clone(), origin),
            None => origins.remove(peer),
        };
    }

    /// Reads where this box serves the app, so its record streams announce it.
    async fn check_announced_origin(&self, security: &ConnectionSecurity) {
        if let Ok(access) =
            tokio::time::timeout(ANNOUNCED_ORIGIN_CHECK_TIMEOUT, security.tailscale.status()).await
        {
            self.note_tailscale_access(&access);
        } else {
            tracing::debug!("reading the announced Tailscale origin timed out");
        }
    }

    /// Reads the joined peers again now, as a join or a leave asks.
    pub(crate) fn peers_changed(&self) {
        self.0.peers_changed.notify_one();
    }

    /// Reconnects every observer now.
    pub(crate) fn request_sync(&self) {
        self.0.syncs.send_replace(());
    }

    fn lock_peers(&self) -> std::sync::MutexGuard<'_, BTreeMap<MachineName, WorkspacePeerState>> {
        self.0.peers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records `peer`'s state, returning whether it changed.
    fn record_peer(&self, peer: &MachineName, state: WorkspacePeerState) -> bool {
        let mut peers = self.lock_peers();
        let changed = peers.get(peer) != Some(&state);
        peers.insert(peer.clone(), state);
        changed
    }

    /// Reads the store's last revision now.
    pub(crate) async fn refresh(&self, database: &sqlx::SqlitePool) {
        let identity = async {
            let mut connection = database.acquire().await?;
            get_workspace_store::execute(GetWorkspaceStore, &mut connection).await
        };
        match identity.await {
            Ok(identity) => self.observe(identity.sync_rev),
            Err(error) => {
                tracing::warn!(
                    error = format!("{error:#}"),
                    "reading the workspace store failed"
                );
            }
        }
    }

    /// Follows the store until cancelled: after each committed change and at least every few
    /// seconds, for writes no committed change announces.
    pub(crate) async fn follow_store(
        self,
        database: sqlx::SqlitePool,
        mut changes: broadcast::Receiver<CommittedChange>,
        cancellation: CancellationToken,
    ) {
        loop {
            self.refresh(&database).await;
            tokio::select! {
                () = cancellation.cancelled() => return,
                _ = changes.recv() => {}
                () = tokio::time::sleep(STORE_POLL_INTERVAL) => {}
            }
        }
    }

    /// Observes every joined peer that is a configured host until cancelled, starting an
    /// observer when a join adds a peer and stopping it when a leave removes one.
    pub(crate) async fn run(
        self,
        state: AppState,
        security: ConnectionSecurity,
        cancellation: CancellationToken,
    ) {
        let local_writes = tokio::spawn(self.clone().follow_local_writes(
            state.clone(),
            security.clone(),
            cancellation.clone(),
        ));
        let mut observers = Observers::new();
        let mut origin_checked_at = None::<tokio::time::Instant>;
        loop {
            let joined = self.joined_peers(&state).await;
            if !joined.is_empty()
                && origin_checked_at
                    .is_none_or(|checked| checked.elapsed() >= ANNOUNCED_ORIGIN_CHECK_INTERVAL)
            {
                origin_checked_at = Some(tokio::time::Instant::now());
                self.check_announced_origin(&security).await;
            }
            self.reconcile(&mut observers, joined, &state, &security, &cancellation);
            tokio::select! {
                () = cancellation.cancelled() => break,
                () = self.0.peers_changed.notified() => {}
                () = tokio::time::sleep(PEERS_POLL_INTERVAL) => {}
            }
        }
        for (_, (stop, task)) in observers {
            stop.cancel();
            let _ = task.await;
        }
        let _ = local_writes.await;
    }

    /// Follows this box's own writes until cancelled: wakes the record streams as soon as a
    /// device pairs or is revoked here, so a revocation reaches peers at once, and tries the
    /// parked records again first, after each change here, and every so often while any wait.
    async fn follow_local_writes(
        self,
        state: AppState,
        security: ConnectionSecurity,
        cancellation: CancellationToken,
    ) {
        let mut committed = self.committed();
        let mut pairing = security.pairing_changes.subscribe();
        loop {
            if self.0.parked_waiting.load(Ordering::Relaxed) {
                self.retry_parked(&state, &security).await;
            }
            tokio::select! {
                () = cancellation.cancelled() => return,
                Ok(()) = pairing.changed() => self.refresh(&state.database).await,
                Ok(()) = committed.changed() => {}
                () = tokio::time::sleep(PARKED_RETRY_INTERVAL) => {}
            }
        }
    }

    async fn retry_parked(&self, state: &AppState, security: &ConnectionSecurity) {
        let retried = retry_parked_workspace_records::execute(
            RetryParkedWorkspaceRecords {
                now_unix_millis: now_unix_millis(),
            },
            &state.db,
        )
        .await;
        match retried {
            Ok(retried) => {
                self.0
                    .parked_waiting
                    .store(!retried.parked.is_empty(), Ordering::Relaxed);
                publish_kinds(state, security, &retried.applied).await;
                self.observe(retried.sync_rev);
            }
            Err(error) => {
                tracing::warn!(
                    error = format!("{error:#}"),
                    "retrying parked workspace records failed"
                );
            }
        }
    }

    /// Stops the observers of peers no longer joined and starts one for each newly joined peer.
    fn reconcile(
        &self,
        observers: &mut Observers,
        joined: Vec<(MachineName, RemoteHost)>,
        state: &AppState,
        security: &ConnectionSecurity,
        cancellation: &CancellationToken,
    ) {
        observers.retain(|peer, (stop, _)| {
            let keep = joined.iter().any(|(joined, _)| joined == peer);
            if !keep {
                stop.cancel();
            }
            keep
        });
        self.lock_peers()
            .retain(|peer, _| joined.iter().any(|(joined, _)| joined == peer));
        for (peer, host) in joined {
            if observers.contains_key(&peer) {
                continue;
            }
            self.record_peer(&peer, WorkspacePeerState::Pending);
            let stop = cancellation.child_token();
            let task = tokio::spawn(self.clone().observe_peer(
                state.clone(),
                security.clone(),
                (peer.clone(), host),
                stop.clone(),
            ));
            observers.insert(peer, (stop, task));
        }
    }

    /// The joined peers this server can dial, each by the configured alias that names it.
    async fn joined_peers(&self, state: &AppState) -> Vec<(MachineName, RemoteHost)> {
        let peers = async {
            let mut connection = state.database.acquire().await?;
            get_workspace_peers::execute(GetWorkspacePeers, &mut connection).await
        };
        let peers = match peers.await {
            Ok(peers) => peers,
            Err(error) => {
                tracing::warn!(
                    error = format!("{error:#}"),
                    "reading workspace peers failed"
                );
                return Vec::new();
            }
        };
        peers
            .into_iter()
            .filter_map(|peer| {
                let host = state
                    .remote_hosts
                    .configured()
                    .iter()
                    .find(|host| host.as_ref() == peer.machine.as_ref())
                    .cloned();
                if host.is_none() {
                    tracing::warn!(
                        peer = %peer.machine,
                        "a joined workspace peer is not a configured host; it is not replicated"
                    );
                }
                host.map(|host| (peer.machine, host))
            })
            .collect()
    }

    /// Pulls `host`'s records until stopped, retrying with a growing delay after each failure.
    async fn observe_peer(
        self,
        state: AppState,
        security: ConnectionSecurity,
        (peer, host): (MachineName, RemoteHost),
        stop: CancellationToken,
    ) {
        let mut syncs = self.0.syncs.subscribe();
        let mut delays = RetryDelay::new(RETRY_DELAY_MIN, RETRY_DELAY_MAX);
        loop {
            syncs.borrow_and_update();
            let follow = Follow {
                state: &state,
                security: &security,
                host: &host,
                peer: &peer,
                stop: &stop,
            };
            let state_after = match self.follow(follow, &mut syncs, &mut delays).await {
                PeerEnd::Left | PeerEnd::Stopped => return,
                PeerEnd::Resync => {
                    delays.after(true);
                    continue;
                }
                PeerEnd::Failed(error) => {
                    let reason = format!("{error:#}");
                    tracing::debug!(%host, %reason, "pulling workspace records failed");
                    WorkspacePeerState::Unreachable(reason)
                }
                PeerEnd::ApplyFailed(error) => {
                    WorkspacePeerState::Refused(format!("applying its records failed: {error:#}"))
                }
                PeerEnd::Unsupported(reason) => WorkspacePeerState::Unsupported(reason),
                PeerEnd::Refused(reason) => WorkspacePeerState::Refused(reason),
            };
            if self.record_peer(&peer, state_after.clone())
                && let WorkspacePeerState::Refused(reason) | WorkspacePeerState::Unsupported(reason) =
                    &state_after
            {
                tracing::warn!(%host, %reason, "the workspace peer is not replicated");
            }
            tokio::select! {
                () = stop.cancelled() => return,
                () = tokio::time::sleep(delays.after(false)) => {}
                Ok(()) = syncs.changed() => {}
            }
        }
    }

    /// Connects to the host from its cursor and applies what it sends until the stream ends. A
    /// stop or a sync request ends it only while it waits for the host, never while a page
    /// applies and announces what it changed, so a committed revocation always ends the device's
    /// sessions.
    async fn follow(
        &self,
        follow: Follow<'_>,
        syncs: &mut watch::Receiver<()>,
        delays: &mut RetryDelay,
    ) -> PeerEnd {
        let Follow {
            state,
            host,
            peer,
            stop,
            ..
        } = follow;
        let cursor = async {
            let mut connection = state.database.acquire().await?;
            get_workspace_peers::execute(GetWorkspacePeers, &mut connection).await
        };
        let cursor = match cursor.await {
            Ok(peers) => match peers.into_iter().find(|joined| joined.machine == *peer) {
                Some(joined) => joined.cursor,
                None => return PeerEnd::Left,
            },
            Err(error) => return PeerEnd::Failed(error),
        };
        let mut observer = match state.remote_hosts.client.watch_workspace(host, cursor) {
            Ok(observer) => observer,
            Err(error) => return PeerEnd::Failed(error),
        };
        let announcement = match interruptible(next_response(&mut observer), stop, syncs).await {
            Ok(pb::watch_workspace_response::Response::Announcement(mut announcement)) => {
                let origin = announcement
                    .https_origin
                    .take()
                    .and_then(|origin| HttpsConnectionOrigin::try_new(&origin).ok());
                if announcement.machine == peer.as_ref() {
                    self.record_peer_origin(peer, origin);
                }
                match WorkspaceAnnouncement::try_from(announcement) {
                    Ok(announcement) => announcement,
                    Err(error) => return PeerEnd::Failed(error.into()),
                }
            }
            Ok(pb::watch_workspace_response::Response::Records(_)) => {
                return PeerEnd::Failed(anyhow::anyhow!(
                    "{host} sent records before announcing its store"
                ));
            }
            Err(end) => return end,
        };
        if announcement.machine != *peer {
            return PeerEnd::Refused(format!(
                "{host} announces itself as {}; its `[remote] name` must be the name this machine \
                 dials it by",
                announcement.machine
            ));
        }
        self.record_peer(peer, WorkspacePeerState::Synced);
        delays.after(true);
        loop {
            let records = match interruptible(next_response(&mut observer), stop, syncs).await {
                Ok(pb::watch_workspace_response::Response::Records(records)) => records,
                Ok(pb::watch_workspace_response::Response::Announcement(_)) => {
                    return PeerEnd::Failed(anyhow::anyhow!("{host} announced its store twice"));
                }
                Err(end) => return end,
            };
            match self.apply(follow, &announcement, records).await {
                Ok(true) => {}
                Ok(false) => return PeerEnd::Left,
                Err(end) => return end,
            }
            self.record_peer(peer, WorkspacePeerState::Synced);
            delays.after(true);
        }
    }

    /// Applies one page, announcing what it changed; returns whether this box still holds the
    /// peer.
    async fn apply(
        &self,
        follow: Follow<'_>,
        announcement: &WorkspaceAnnouncement,
        records: pb::WorkspaceRecords,
    ) -> Result<bool, PeerEnd> {
        let Follow {
            state,
            security,
            host,
            peer,
            ..
        } = follow;
        let caught_up = !records.more;
        let (page, unread) = mimux_wire::decode_readable_workspace_records(records)
            .map_err(|error| PeerEnd::Failed(error.into()))?;
        for record in &unread {
            tracing::warn!(
                %host,
                kind = %record.record.kind,
                key = %record.record.key,
                reason = %record.reason,
                "a workspace record this Mimux cannot read waits parked"
            );
        }
        let applied = apply_workspace_records::execute(
            ApplyWorkspaceRecords {
                peer: peer.clone(),
                incarnation: announcement.incarnation,
                page,
                unread,
                caught_up,
                now_unix_millis: now_unix_millis(),
            },
            &state.db,
        )
        .await
        .map_err(PeerEnd::ApplyFailed)?;
        for (id, refusal) in &applied.parked {
            tracing::warn!(peer = %peer, record = %id, %refusal, "a workspace record waits to apply");
        }
        for id in &applied.kept {
            tracing::info!(peer = %peer, record = %id, "a deleted workspace record is still referenced here; keeping it");
        }
        self.0
            .parked_waiting
            .store(!applied.parked.is_empty(), Ordering::Relaxed);
        publish_kinds(state, security, &applied.applied).await;
        self.observe(applied.sync_rev);
        Ok(applied.peer_held)
    }
}

/// What following one peer reads and answers to.
#[derive(Clone, Copy)]
struct Follow<'follow> {
    state: &'follow AppState,
    security: &'follow ConnectionSecurity,
    host: &'follow RemoteHost,
    peer: &'follow MachineName,
    stop: &'follow CancellationToken,
}

/// Waits for `future` unless the observer is stopped or asked to sync first.
async fn interruptible<T>(
    future: impl Future<Output = Result<T, PeerEnd>>,
    stop: &CancellationToken,
    syncs: &mut watch::Receiver<()>,
) -> Result<T, PeerEnd> {
    tokio::select! {
        () = stop.cancelled() => Err(PeerEnd::Stopped),
        Ok(()) = syncs.changed() => Err(PeerEnd::Resync),
        result = future => result,
    }
}

/// Why following a peer stopped.
enum PeerEnd {
    /// This box left the peer.
    Left,
    /// The observer was told to stop.
    Stopped,
    /// A sync request asks to reconnect now.
    Resync,
    Failed(anyhow::Error),
    /// Applying the peer's records failed here, which waiting for the peer does not mend.
    ApplyFailed(anyhow::Error),
    Unsupported(String),
    Refused(String),
}

async fn next_response(
    observer: &mut SshWorkspaceObserver,
) -> Result<pb::watch_workspace_response::Response, PeerEnd> {
    let frame = observer.next_frame().await.map_err(|end| match end {
        WorkspaceWatchEnd::Unsupported(reason) => PeerEnd::Unsupported(reason),
        WorkspaceWatchEnd::Failed(error) => PeerEnd::Failed(error),
    })?;
    pb::WatchWorkspaceResponse::decode(frame.as_slice())
        .map_err(|error| PeerEnd::Failed(error.into()))?
        .response
        .ok_or_else(|| PeerEnd::Failed(anyhow::anyhow!("an empty workspace response")))
}

/// Announces what a page changed, as the handlers that make those changes locally do, and ends
/// the sessions of the devices it removed.
pub(crate) async fn publish_kinds(
    state: &AppState,
    security: &ConnectionSecurity,
    applied: &[(
        WorkspaceRecordKind,
        mimux_application::workspace::workspace_store::WorkspaceApplied,
    )],
) {
    let mut changes = Vec::new();
    for (kind, effects) in applied {
        match kind {
            WorkspaceRecordKind::TerminalAction
            | WorkspaceRecordKind::TerminalBuiltInAction
            | WorkspaceRecordKind::TerminalWidgetControl
            | WorkspaceRecordKind::TerminalKeybar
            | WorkspaceRecordKind::CmdPaletteMenu
            | WorkspaceRecordKind::TerminalControls => {
                changes.push(CommittedChange::TerminalConfiguration);
            }
            WorkspaceRecordKind::TerminalLayout => changes.extend([
                CommittedChange::TerminalConfiguration,
                CommittedChange::ProjectCatalog,
                CommittedChange::ProfileSettings,
            ]),
            WorkspaceRecordKind::SystemSettings => changes.extend([
                CommittedChange::SystemSettings,
                CommittedChange::TerminalConfiguration,
            ]),
            WorkspaceRecordKind::Project => changes.push(CommittedChange::ProjectCatalog),
            WorkspaceRecordKind::ProjectTabs => changes.push(CommittedChange::ProjectTerminalTabs),
            WorkspaceRecordKind::Profile | WorkspaceRecordKind::ProfileOrder => {
                changes.push(CommittedChange::ProfileSettings);
            }
            WorkspaceRecordKind::ProfileProjects => {}
            WorkspaceRecordKind::PairedDevice => {
                if let Some(device) = &effects.device_removed {
                    security.end_device_sessions(device).await;
                } else {
                    security.pairing_changes.send_replace(());
                }
            }
        }
        changes.extend(
            effects
                .profiles
                .iter()
                .map(|profile| CommittedChange::ProfileMembership(*profile)),
        );
    }
    let mut published: Vec<String> = Vec::new();
    for change in changes {
        let key = format!("{change:?}");
        if !published.contains(&key) {
            published.push(key);
            state.committed_changes.publish(change);
        }
    }
}
