//! Replicates the registry between boxes: versions this box's writes, serves its state to peers,
//! and follows every configured peer through its forwarded socket. Replication runs beside the
//! RPC services and never blocks or stops local serving.

use std::{sync::Arc, time::Duration};

use pwf_application::{ports::replica_store::ReplicaStore as _, task::task_claims::TaskClaims};
use pwf_infra::replication_config;
use pwf_models::replication::ReplicationConfig;
use pwf_wire::{pb, proto::replication::replica_claims_notice};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, watch};
use tonic::Status;

use crate::AppState;

mod peer;

const WATCHERS_MAX: usize = 16;
const WATCH_STREAM_BUFFER: usize = 4;
/// Versions registry writes that bypassed the stores' change notices, such as edits made with
/// the `sqlite3` shell while the server ran.
const LOCAL_CHANGES_INTERVAL: Duration = Duration::from_secs(30);

/// Intervals that bound how replication waits and retries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplicationTiming {
    /// First wait after a peer is unreachable; each further failure doubles it.
    pub retry_delay_min: Duration,
    pub retry_delay_max: Duration,
    /// Wait before retrying a peer whose server cannot replicate, such as an older release.
    pub incompatible_retry_delay: Duration,
    /// Pulls a followed peer's state this often even without change notices.
    pub safety_pull_interval: Duration,
    /// Interval between heartbeats this box sends to its watchers.
    pub heartbeat: Duration,
    /// Silence after which a followed peer's connection counts as lost.
    pub silence_max: Duration,
    /// How long a box other than the fleet's conflict resolver leaves a task conflict copy to
    /// the resolver before resolving it itself.
    pub conflict_copy_grace: Duration,
}

impl Default for ReplicationTiming {
    fn default() -> Self {
        Self {
            retry_delay_min: Duration::from_secs(2),
            retry_delay_max: Duration::from_secs(30),
            incompatible_retry_delay: Duration::from_mins(5),
            safety_pull_interval: Duration::from_mins(1),
            heartbeat: Duration::from_secs(5),
            silence_max: Duration::from_secs(15),
            conflict_copy_grace: Duration::from_mins(2),
        }
    }
}

/// Notifies watching peers after each change to this box's replicated state, and sends them
/// this box's live task claims.
#[derive(Clone)]
pub(crate) struct ReplicaHub {
    revision: Arc<watch::Sender<u64>>,
    claims: Arc<TaskClaims>,
    claims_revision: Arc<watch::Sender<u64>>,
    watchers: Arc<Semaphore>,
    closing: Arc<watch::Sender<bool>>,
    heartbeat: Duration,
}

impl ReplicaHub {
    pub(crate) fn new(heartbeat: Duration) -> Self {
        let claims_revision = Arc::new(watch::channel(0).0);
        let claims = TaskClaims::with_local_change_listener({
            let claims_revision = Arc::clone(&claims_revision);
            move || advance(&claims_revision)
        });
        Self {
            revision: Arc::new(watch::channel(0).0),
            claims: Arc::new(claims),
            claims_revision,
            watchers: Arc::new(Semaphore::new(WATCHERS_MAX)),
            closing: Arc::new(watch::channel(false).0),
            heartbeat,
        }
    }

    #[must_use]
    pub(crate) fn with_heartbeat(mut self, heartbeat: Duration) -> Self {
        self.heartbeat = heartbeat;
        self
    }

    /// The live claim registry whose own claims this hub sends to watching peers.
    pub(crate) fn task_claims(&self) -> Arc<TaskClaims> {
        Arc::clone(&self.claims)
    }

    pub(crate) fn publish(&self) {
        advance(&self.revision);
    }

    pub(crate) fn close(&self) {
        self.closing.send_replace(true);
    }
}

fn advance(revision: &watch::Sender<u64>) {
    revision.send_modify(|revision| *revision = revision.wrapping_add(1));
}

type WatchItem = Result<pb::WatchReplicaChangesResponse, Status>;

/// Opens a change-notice stream that starts with a heartbeat, so a peer that pulls after the
/// first message misses no change, followed by this box's live claims.
pub(crate) fn watch(hub: &ReplicaHub) -> Result<mpsc::Receiver<WatchItem>, Status> {
    let permit = Arc::clone(&hub.watchers)
        .try_acquire_owned()
        .map_err(|_| Status::resource_exhausted("too many replica watchers are connected"))?;
    let mut revision = hub.revision.subscribe();
    revision.mark_unchanged();
    let mut claims_revision = hub.claims_revision.subscribe();
    claims_revision.mark_changed();
    let (sender, receiver) = mpsc::channel(WATCH_STREAM_BUFFER);
    tokio::spawn(stream_changes(
        hub.clone(),
        revision,
        claims_revision,
        sender,
        permit,
    ));
    Ok(receiver)
}

async fn stream_changes(
    hub: ReplicaHub,
    mut revision: watch::Receiver<u64>,
    mut claims_revision: watch::Receiver<u64>,
    sender: mpsc::Sender<WatchItem>,
    _permit: OwnedSemaphorePermit,
) {
    let mut closing = hub.closing.subscribe();
    let mut ticker =
        tokio::time::interval_at(tokio::time::Instant::now() + hub.heartbeat, hub.heartbeat);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut response = heartbeat();
    loop {
        let sent = tokio::select! {
            biased;
            _ = closing.wait_for(|closing| *closing) => return,
            sent = sender.send(Ok(response)) => sent.is_ok(),
        };
        if !sent {
            return;
        }
        response = tokio::select! {
            biased;
            _ = closing.wait_for(|closing| *closing) => {
                let _ = sender.try_send(Err(Status::unavailable("pwf-server is shutting down")));
                return;
            }
            () = sender.closed() => return,
            changed = revision.changed() => {
                if changed.is_err() {
                    return;
                }
                notice(pb::watch_replica_changes_response::Event::Changed(pb::ReplicaChanged {
                    revision: *revision.borrow_and_update(),
                }))
            }
            _ = ticker.tick() => heartbeat(),
            changed = claims_revision.changed() => {
                if changed.is_err() {
                    return;
                }
                replica_claims_notice(hub.claims.list_local())
            }
        };
    }
}

fn heartbeat() -> pb::WatchReplicaChangesResponse {
    notice(pb::watch_replica_changes_response::Event::Heartbeat(
        pb::ReplicaHeartbeat {},
    ))
}

fn notice(event: pb::watch_replica_changes_response::Event) -> pb::WatchReplicaChangesResponse {
    pb::WatchReplicaChangesResponse { event: Some(event) }
}

/// Reads the replication configuration; an invalid file is reported and leaves this box
/// standalone rather than stopping the server.
pub(crate) fn load_config() -> Option<ReplicationConfig> {
    let loaded = replication_config::replication_config_path()
        .and_then(|path| replication_config::load_replication_config(&path));
    match loaded {
        Ok(Some(config)) => {
            tracing::info!(
                box_name = %config.box_name(),
                peers = ?config.peers().iter().map(ToString::to_string).collect::<Vec<_>>(),
                seed_from = config.seed_from().map(tracing::field::display),
                "replication configured"
            );
            Some(config)
        }
        Ok(None) => {
            tracing::info!("replication is not configured; serving standalone");
            None
        }
        Err(error) => {
            tracing::error!(%error, "replication configuration is invalid; serving standalone");
            None
        }
    }
}

/// Versions rows that predate replication, or writes made while no server ran, before any RPC
/// can write.
pub(crate) async fn record_startup_changes(state: &AppState) {
    if let Err(error) = state.replica.record_local_changes().await {
        tracing::error!(%error, "versioning registry writes at startup failed");
    }
}

/// Runs until shutdown: versions local registry writes and follows every configured peer.
pub(crate) async fn run(state: AppState, shutdown: watch::Receiver<bool>) {
    let mut peers = tokio::task::JoinSet::new();
    if let Some(config) = &state.replication {
        for peer in config.peers() {
            peers.spawn(peer::follow(
                state.clone(),
                Arc::clone(config),
                peer.clone(),
                shutdown.clone(),
            ));
        }
    }
    record_local_changes(&state, shutdown).await;
    while let Some(joined) = peers.join_next().await {
        if let Err(error) = joined {
            tracing::error!(%error, "replication peer worker failed");
        }
    }
}

async fn record_local_changes(state: &AppState, mut shutdown: watch::Receiver<bool>) {
    let mut ticker = tokio::time::interval(LOCAL_CHANGES_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut failing = false;
    let mut notification_pending = false;
    loop {
        let notified = tokio::select! {
            biased;
            _ = shutdown.wait_for(|stopping| *stopping) => return,
            () = state.registry_changed.notified() => true,
            _ = ticker.tick() => false,
        };
        notification_pending |= notified;
        match state.replica.record_local_changes().await {
            Ok(recorded) => {
                failing = false;
                // Counter reservations change no entry but still interest peers.
                if notification_pending || recorded > 0 {
                    state.replica_hub.publish();
                }
                notification_pending = false;
            }
            Err(error) if !failing => {
                failing = true;
                tracing::warn!(%error, "versioning registry writes failed; retrying");
            }
            Err(_) => {}
        }
    }
}

#[cfg(test)]
mod tests;
