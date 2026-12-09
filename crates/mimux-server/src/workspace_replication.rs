//! Replicates every module's records with the joined peers through the replica layer: follows the
//! store's change sequence, which the streams to peers serve, and pulls each joined peer's records
//! and presence lists over SSH, applying the records through the modules' kinds and announcing
//! what changed so open clients refresh in place.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    future::Future,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use mimux_application::{
    ports::app_db::AppDb as _,
    workspace::{kinds::CoreRecordKinds, workspace_store::WorkspaceApplied},
};
use mimux_infra::{
    app_db::SqliteAppDb,
    ssh::{SshWorkspaceObserver, WorkspaceWatchEnd},
    workspace::store::SqliteWorkspaceStore,
};
use mimux_models::{
    MachineName, RemoteHost, RemoteHostPowerChangeKind, RemoteHostSignOfLife,
    connections::{HttpsConnectionOrigin, TailscaleAccess},
    workspace::WorkspaceRecordKind,
};
use mimux_replica_application::{
    apply_replica_records::{self, ApplyReplicaRecords},
    combined_kinds::{CombinedApplied, CombinedRecordKinds},
    get_replica_peers::{self, GetReplicaPeers},
    get_replica_store::{self, GetReplicaStore},
    retry_parked_replica_records::{self, RetryParkedReplicaRecords},
};
use mimux_replica_models::{
    PresenceList, REPLICA_FORMAT, RecordName, ReplicaAnnouncement, ReplicaPeerState,
    ReplicaSyncRevision, ReplicaWallTime,
};
use mimux_wire::pb;
use prost::Message as _;
use tokio::{
    sync::{Notify, broadcast, watch},
    time::Instant,
};
use tokio_util::sync::CancellationToken;

mod joining;
mod presence;

pub(crate) use joining::JoinError;
pub(crate) use presence::{
    LocalPresence, PeersTold, PresenceConfirmation, PresenceDelivery, PresenceLists,
    PresenceParting, PresenceRevision, ReplicaPresence, presence_changes,
};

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
/// How long the stream of a host that announced it goes down may stay open here: longer than the
/// host waits for this box's acknowledgement, since ending the stream sooner could lose that. The
/// host can suspend before the end of its stream leaves it, and `ssh` would take a minute and more
/// to notice.
const DOWN_STREAM_DURATION_MAX: Duration = Duration::from_secs(2);
const RETRY_DELAY_MIN: Duration = Duration::from_secs(2);
const RETRY_DELAY_MAX: Duration = Duration::from_mins(2);

#[derive(Clone)]
pub(crate) struct WorkspaceReplication(Arc<Inner>);

/// Each observed peer's stop token and task.
type Observers = HashMap<MachineName, (CancellationToken, tokio::task::JoinHandle<()>)>;

struct Inner {
    committed: watch::Sender<ReplicaSyncRevision>,
    /// Every peer this box joined, configured host or not, as last read.
    joined: Mutex<Option<BTreeSet<MachineName>>>,
    /// How this box replicates each peer it observes now.
    peers: Mutex<BTreeMap<MachineName, ReplicaPeerState>>,
    /// Wakes the observers' owner when a join or leave changes the peers.
    peers_changed: Notify,
    /// Reconnects every observer, whether it follows its peer or waits out a retry.
    syncs: watch::Sender<()>,
    /// Ends the retry delay of every observer waiting one out, leaving connected observers be.
    retry_delays_ended: Notify,
    /// Whether records may wait parked, which starts true so the first retry follows startup.
    parked_waiting: AtomicBool,
    /// Where each peer last announced it serves the app.
    peer_origins: Mutex<BTreeMap<MachineName, HttpsConnectionOrigin>>,
    /// Where this box serves the app, which its record streams announce.
    announced_origin: Mutex<Option<HttpsConnectionOrigin>>,
    presence: ReplicaPresence,
}

impl Default for WorkspaceReplication {
    fn default() -> Self {
        Self(Arc::new(Inner {
            committed: watch::Sender::new(ReplicaSyncRevision::default()),
            joined: Mutex::new(None),
            peers: Mutex::new(BTreeMap::new()),
            peers_changed: Notify::new(),
            syncs: watch::Sender::new(()),
            retry_delays_ended: Notify::new(),
            parked_waiting: AtomicBool::new(true),
            peer_origins: Mutex::new(BTreeMap::new()),
            announced_origin: Mutex::new(None),
            presence: ReplicaPresence::default(),
        }))
    }
}

/// Every module's record kinds this box replicates: core's, then the tasks module's, then the git
/// module's.
pub(crate) type ModuleRecordKinds = CombinedRecordKinds<
    CombinedRecordKinds<CoreRecordKinds<SqliteWorkspaceStore>, pwf_server::TasksRecordKinds>,
    gtl_server::GitRecordKinds,
>;

/// What applying one record changed, in the module that applied it.
pub(crate) type ModuleApplied = CombinedApplied<
    CombinedApplied<(WorkspaceRecordKind, WorkspaceApplied), pwf_server::TasksApplied>,
    gtl_server::GitApplied,
>;

/// The record kinds this box replicates: core's, applying through the shared stores, the tasks
/// module's, resolving its projects' `~/` paths against this user's home, and the git module's
/// project settings.
pub(crate) fn record_kinds(db: &SqliteAppDb) -> anyhow::Result<ModuleRecordKinds> {
    let home = crate::tasks_module::user_home()?;
    CombinedRecordKinds::new(
        CombinedRecordKinds::new(
            CoreRecordKinds::new(db.workspace())?,
            pwf_server::TasksRecordKinds::new(home)?,
        )?,
        gtl_server::GitRecordKinds::new()?,
    )
}

pub(crate) fn now_replica_wall_time() -> ReplicaWallTime {
    ReplicaWallTime::from_unix_millis(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| {
                i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
            }),
    )
}

impl WorkspaceReplication {
    /// The presence lists this box streams to its peers and keeps of theirs.
    pub(crate) fn presence(&self) -> &ReplicaPresence {
        &self.0.presence
    }

    /// The last revision the store was seen to commit, which only moves forward.
    pub(crate) fn committed(&self) -> watch::Receiver<ReplicaSyncRevision> {
        self.0.committed.subscribe()
    }

    /// Records that the store committed through `sync_rev`, waking the streams behind it.
    pub(crate) fn observe(&self, sync_rev: ReplicaSyncRevision) {
        self.0.committed.send_if_modified(|held| {
            let advanced = sync_rev > *held;
            if advanced {
                *held = sync_rev;
            }
            advanced
        });
    }

    /// How this box replicates each peer it observes, by name.
    pub(crate) fn peer_states(&self) -> BTreeMap<MachineName, ReplicaPeerState> {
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

    /// Every peer this box joined, or `None` before they were read.
    pub(crate) fn joined(&self) -> Option<BTreeSet<MachineName>> {
        self.0
            .joined
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Reads the joined peers again now, as a join or a leave asks.
    pub(crate) fn peers_changed(&self) {
        self.0.peers_changed.notify_one();
    }

    /// Reconnects every observer now.
    pub(crate) fn request_sync(&self) {
        self.0.syncs.send_replace(());
    }

    /// Has every observer that waits out a retry delay try its peer now, as a peer watching this
    /// box's records shows the boxes reach each other again, such as a peer that woke after its
    /// stream from this box dropped.
    pub(crate) fn end_retry_delays(&self) {
        self.0.retry_delays_ended.notify_waiters();
    }

    fn lock_peers(&self) -> std::sync::MutexGuard<'_, BTreeMap<MachineName, ReplicaPeerState>> {
        self.0.peers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records `peer`'s state, returning whether it changed.
    fn record_peer(&self, peer: &MachineName, state: ReplicaPeerState) -> bool {
        let mut peers = self.lock_peers();
        let changed = peers.get(peer) != Some(&state);
        peers.insert(peer.clone(), state);
        changed
    }

    /// Reads the store's last revision now.
    pub(crate) async fn refresh(&self, db: &SqliteAppDb) {
        match get_replica_store::execute(GetReplicaStore, db).await {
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
        db: SqliteAppDb,
        mut changes: broadcast::Receiver<CommittedChange>,
        cancellation: CancellationToken,
    ) {
        loop {
            self.refresh(&db).await;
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
                Ok(()) = pairing.changed() => self.refresh(&state.db).await,
                Ok(()) = committed.changed() => {}
                () = tokio::time::sleep(PARKED_RETRY_INTERVAL) => {}
            }
        }
    }

    async fn retry_parked(&self, state: &AppState, security: &ConnectionSecurity) {
        let retried = async {
            retry_parked_replica_records::execute(
                RetryParkedReplicaRecords {
                    now: now_replica_wall_time(),
                },
                &state.db,
                &record_kinds(&state.db)?,
            )
            .await
        }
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
            self.record_peer(&peer, ReplicaPeerState::Pending);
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
        let peers = match get_replica_peers::execute(GetReplicaPeers, &state.db).await {
            Ok(peers) => peers,
            Err(error) => {
                tracing::warn!(
                    error = format!("{error:#}"),
                    "reading workspace peers failed"
                );
                return Vec::new();
            }
        };
        *self.0.joined.lock().unwrap_or_else(PoisonError::into_inner) =
            Some(peers.iter().map(|peer| peer.machine.clone()).collect());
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

    /// Pulls `host`'s records until stopped, retrying with a growing delay after each failure, or
    /// at once when the host monitor finds the host answering again or a peer watches this box's
    /// records.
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
                    ReplicaPeerState::Unreachable(reason)
                }
                PeerEnd::ApplyFailed(error) => {
                    ReplicaPeerState::Refused(format!("applying its records failed: {error:#}"))
                }
                PeerEnd::Unsupported(reason) => ReplicaPeerState::Unsupported(reason),
                PeerEnd::Refused(reason) => ReplicaPeerState::Refused(reason),
            };
            if self.record_peer(&peer, state_after.clone())
                && let ReplicaPeerState::Refused(reason) | ReplicaPeerState::Unsupported(reason) =
                    &state_after
            {
                tracing::warn!(%host, %reason, "the workspace peer is not replicated");
            }
            tokio::select! {
                () = stop.cancelled() => return,
                () = tokio::time::sleep(delays.after(false)) => {}
                Ok(()) = syncs.changed() => {}
                () = state.remote_hosts.answers_again(&host) => delays.reset(),
                () = self.0.retry_delays_ended.notified() => delays.reset(),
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
        let cursor = match get_replica_peers::execute(GetReplicaPeers, &state.db).await {
            Ok(peers) => match peers.into_iter().find(|joined| joined.machine == *peer) {
                Some(joined) => joined.cursor,
                None => return PeerEnd::Left,
            },
            Err(error) => return PeerEnd::Failed(error),
        };
        let watched =
            state
                .remote_hosts
                .client
                .watch_workspace(host, cursor, Some(&state.local_machine));
        let mut observer = match watched {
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
                match ReplicaAnnouncement::try_from(announcement) {
                    Ok(announcement) => announcement,
                    Err(error) => return PeerEnd::Failed(error.into()),
                }
            }
            Ok(
                pb::watch_workspace_response::Response::Records(_)
                | pb::watch_workspace_response::Response::Presence(_),
            ) => {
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
        if !announcement.readable() {
            return PeerEnd::Unsupported(format!(
                "{host} streams records in format {} and this Mimux reads format {}; update both \
                 boxes to one build",
                announcement.format.get(),
                REPLICA_FORMAT.get()
            ));
        }
        if self.record_peer(peer, ReplicaPeerState::Synced) {
            state
                .remote_hosts
                .observe_sign_of_life(host, RemoteHostSignOfLife::ReplicationReconnected);
        }
        delays.after(true);
        let ended = self
            .follow_stream(follow, &announcement, &mut observer, syncs, delays)
            .await;
        self.0.presence.lapse(peer);
        state
            .remote_hosts
            .record_sleep_holds(host, mimux_models::sleep_hold::SleepHolds::default());
        state.remote_hosts.record_wakeable_hosts(host, Vec::new());
        ended
    }

    /// Applies each page the host sends and keeps each presence list it sends, until the stream
    /// ends.
    async fn follow_stream(
        &self,
        follow: Follow<'_>,
        announcement: &ReplicaAnnouncement,
        observer: &mut SshWorkspaceObserver,
        syncs: &mut watch::Receiver<()>,
        delays: &mut RetryDelay,
    ) -> PeerEnd {
        let stop = follow.stop;
        let mut ends_by = None;
        loop {
            let next = next_response_by(observer, ends_by);
            let response = match interruptible(next, stop, syncs).await {
                Ok(response) => response,
                Err(end) => return end,
            };
            let acknowledgement = asked_acknowledgement(&response);
            match announced_power(&response) {
                Some(RemoteHostPowerChangeKind::Down(_)) => {
                    ends_by = Some(Instant::now() + DOWN_STREAM_DURATION_MAX);
                }
                Some(RemoteHostPowerChangeKind::Woke) => ends_by = None,
                None => {}
            }
            if let Some(end) = self.take(follow, announcement, response, delays).await {
                return end;
            }
            if let Some(acknowledgement) = acknowledgement
                && let Err(error) = observer
                    .acknowledge_presence(&acknowledgement.encode_to_vec())
                    .await
            {
                return PeerEnd::Failed(error);
            }
        }
    }

    /// Records what `list` announces about its host's power when it is the peer's `power`
    /// presence list.
    fn take_power_announcement(follow: Follow<'_>, list: &PresenceList) {
        if !mimux_wire::host_power::is_power_presence(list) {
            return;
        }
        let Follow { state, host, .. } = follow;
        match mimux_wire::host_power::decode_power_presence(list) {
            Ok(Some(announcement)) => {
                let kind = announcement.kind;
                let sent_at = jiff::Timestamp::from_millisecond(announcement.sent_at_unix_millis)
                    .ok()
                    .map(|sent_at| sent_at.to_string());
                match kind {
                    RemoteHostPowerChangeKind::Down(down) => {
                        tracing::info!(%host, ?down, sent_at, "remote host announced it goes down");
                    }
                    RemoteHostPowerChangeKind::Woke => {
                        tracing::info!(%host, sent_at, "remote host announced it woke");
                    }
                }
                state.remote_hosts.record_power_change(host, kind);
            }
            Ok(None) => {}
            Err(error) => tracing::debug!(
                %host,
                error = format!("{error:#}"),
                "a remote host's power announcement was unreadable"
            ),
        }
    }

    /// Records what `list` says holds its host's sleep off when it is the peer's `sleep_hold`
    /// presence list.
    fn take_sleep_holds(follow: Follow<'_>, list: &PresenceList) {
        if !mimux_wire::sleep_hold::is_sleep_hold_presence(list) {
            return;
        }
        let Follow { state, host, .. } = follow;
        match mimux_wire::sleep_hold::decode_sleep_hold_presence(list) {
            Ok(holds) => state.remote_hosts.record_sleep_holds(host, holds),
            Err(error) => tracing::debug!(
                %host,
                error = format!("{error:#}"),
                "what holds a remote host's sleep off was unreadable"
            ),
        }
    }

    /// Records the hosts `list` says its host can wake now when it is the peer's `host_wake`
    /// presence list.
    fn take_wakeable_hosts(follow: Follow<'_>, list: &PresenceList) {
        if !mimux_wire::host_wake::is_host_wake_presence(list) {
            return;
        }
        let Follow { state, host, .. } = follow;
        match mimux_wire::host_wake::decode_host_wake_presence(list) {
            Ok(wakeable) => state.remote_hosts.record_wakeable_hosts(host, wakeable),
            Err(error) => tracing::debug!(
                %host,
                error = format!("{error:#}"),
                "the hosts a remote host can wake were unreadable"
            ),
        }
    }

    /// Takes one response after the announcement: applies a page or keeps a presence list;
    /// returns why following ends, if it does.
    async fn take(
        &self,
        follow: Follow<'_>,
        announcement: &ReplicaAnnouncement,
        response: pb::watch_workspace_response::Response,
        delays: &mut RetryDelay,
    ) -> Option<PeerEnd> {
        let Follow { host, peer, .. } = follow;
        match response {
            pb::watch_workspace_response::Response::Records(records) => {
                match self.apply(follow, announcement, records).await {
                    Ok(true) => {}
                    Ok(false) => return Some(PeerEnd::Left),
                    Err(end) => return Some(end),
                }
                self.record_peer(peer, ReplicaPeerState::Synced);
                delays.after(true);
                None
            }
            pb::watch_workspace_response::Response::Presence(presence) => {
                match PresenceList::try_from(presence) {
                    Ok(list) => {
                        Self::take_power_announcement(follow, &list);
                        Self::take_sleep_holds(follow, &list);
                        Self::take_wakeable_hosts(follow, &list);
                        self.0.presence.receive(peer, list);
                        None
                    }
                    Err(error) => Some(PeerEnd::Failed(error.into())),
                }
            }
            pb::watch_workspace_response::Response::Announcement(_) => Some(PeerEnd::Failed(
                anyhow::anyhow!("{host} announced its store twice"),
            )),
        }
    }

    /// Applies one page, announcing what it changed; returns whether this box still holds the
    /// peer.
    async fn apply(
        &self,
        follow: Follow<'_>,
        announcement: &ReplicaAnnouncement,
        records: pb::WorkspaceRecords,
    ) -> Result<bool, PeerEnd> {
        let Follow {
            state,
            security,
            peer,
            ..
        } = follow;
        let caught_up = !records.more;
        let page = mimux_wire::decode_workspace_records(records)
            .map_err(|error| PeerEnd::Failed(error.into()))?;
        let kinds = record_kinds(&state.db).map_err(PeerEnd::ApplyFailed)?;
        let applied = apply_replica_records::execute(
            ApplyReplicaRecords {
                peer: peer.clone(),
                incarnation: announcement.incarnation,
                page,
                caught_up,
                now: now_replica_wall_time(),
            },
            &state.db,
            &kinds,
        )
        .await
        .map_err(PeerEnd::ApplyFailed)?;
        for (name, refusal) in &applied.parked {
            tracing::warn!(peer = %peer, record = %name, %refusal, "a replica record waits to apply");
        }
        for name in &applied.kept {
            tracing::info!(peer = %peer, record = %name, "a deleted replica record is still referenced here; keeping it");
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

/// What `response` announces about its host's power, when it is the host's `power` list.
fn announced_power(
    response: &pb::watch_workspace_response::Response,
) -> Option<RemoteHostPowerChangeKind> {
    let pb::watch_workspace_response::Response::Presence(presence) = response else {
        return None;
    };
    let list = PresenceList::try_from(presence.clone()).ok()?;
    if !mimux_wire::host_power::is_power_presence(&list) {
        return None;
    }
    let announcement = mimux_wire::host_power::decode_power_presence(&list).ok()??;
    Some(announcement.kind)
}

/// The next response, unless the stream of a host that goes down did not end by `ends_by`.
async fn next_response_by(
    observer: &mut SshWorkspaceObserver,
    ends_by: Option<Instant>,
) -> Result<pb::watch_workspace_response::Response, PeerEnd> {
    let Some(ends_by) = ends_by else {
        return next_response(observer).await;
    };
    tokio::time::timeout_at(ends_by, next_response(observer))
        .await
        .unwrap_or_else(|_elapsed| {
            Err(PeerEnd::Failed(anyhow::anyhow!(
                "the host went down with its stream open"
            )))
        })
}

/// The acknowledgement `response` asks for once this box took it.
const fn asked_acknowledgement(
    response: &pb::watch_workspace_response::Response,
) -> Option<pb::WorkspacePresenceAcknowledgement> {
    match response {
        pb::watch_workspace_response::Response::Presence(pb::WorkspacePresence {
            acknowledgement: Some(acknowledgement),
            ..
        }) => Some(pb::WorkspacePresenceAcknowledgement {
            acknowledgement: *acknowledgement,
        }),
        pb::watch_workspace_response::Response::Presence(_)
        | pb::watch_workspace_response::Response::Announcement(_)
        | pb::watch_workspace_response::Response::Records(_) => None,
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
    applied: &[(RecordName, ModuleApplied)],
) {
    let mut changes = Vec::new();
    let mut tasks_applied = false;
    for (_, applied) in applied {
        let (kind, effects) = match applied {
            CombinedApplied::First(CombinedApplied::First(core)) => core,
            CombinedApplied::First(CombinedApplied::Second(_)) => {
                tasks_applied = true;
                continue;
            }
            // The git module reads its settings beside core's projects, so it follows the
            // catalogue.
            CombinedApplied::Second(_) => {
                changes.push(CommittedChange::ProjectCatalog);
                continue;
            }
        };
        match kind {
            WorkspaceRecordKind::TerminalAction
            | WorkspaceRecordKind::TerminalBuiltInAction
            | WorkspaceRecordKind::TerminalWidgetControl
            | WorkspaceRecordKind::TerminalKeybar
            | WorkspaceRecordKind::CmdPaletteMenu
            | WorkspaceRecordKind::TerminalControls
            | WorkspaceRecordKind::TerminalToolLayout => {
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
            WorkspaceRecordKind::PairedDevice | WorkspaceRecordKind::PairedDevicePasscode => {
                match effects
                    .device_removed
                    .as_ref()
                    .or(effects.device_passcode_changed.as_ref())
                {
                    Some(device) => security.end_device_sessions(device).await,
                    None => {
                        security.pairing_changes.send_replace(());
                    }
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
    if tasks_applied && let Some(tasks) = state.tasks.get() {
        tasks.records_applied().await;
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
