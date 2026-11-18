//! Follows one peer: connects through its forwarded socket, pulls and merges its state, then
//! pulls again after each change notice and on a safety interval. Waits back off while the peer
//! is unreachable, and state transitions are logged once rather than on every attempt.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use pwf_application::replication::{
    merge::{MergeOutcome, RejectedProject},
    merge_peer_replica::{self, MergePeerReplica, MergePeerReplicaError},
};
use pwf_local_transport::LocalEndpoint;
use pwf_models::{change::BoxName, replication::ReplicationConfig, task::TaskId};
use pwf_wire::{
    change::BOX_NAME_METADATA_KEY,
    pb::{
        self, replication_service_client::ReplicationServiceClient,
        watch_replica_changes_response::Event,
    },
    proto::replication::{decode_get_replica_state_response, decode_replica_claims},
    task::claim::TaskClaim,
};
use tokio::sync::watch;
use tonic::{
    Code, Request, Status, Streaming,
    service::{Interceptor, interceptor::InterceptedService},
    transport::Channel,
};

use super::ReplicationTiming;
use crate::AppState;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const RESPONSE_BYTES_MAX: usize = 4 * 1024 * 1024;

type Client = ReplicationServiceClient<InterceptedService<Channel, PeerRequest>>;

/// Why a session with the peer ended.
#[derive(Debug)]
enum SessionEnd {
    Shutdown,
    /// The forward is absent or the peer stopped answering.
    Unreachable(String),
    /// The peer answers but cannot replicate with this release, such as an older server.
    Incompatible(String),
    /// The session failed for another reason worth reporting.
    Failed(String),
}

/// One message from the peer's change stream.
enum Notice {
    /// Only proves the peer is alive.
    Heartbeat,
    Changed,
    Claims(BTreeMap<TaskId, TaskClaim>),
}

/// What the logs last reported about the peer, so that each state is reported once.
#[derive(Debug, Default, PartialEq, Eq)]
enum Reported {
    #[default]
    Nothing,
    Following,
    Unreachable,
    Incompatible(String),
    Failed(String),
}

struct Follower {
    state: AppState,
    config: Arc<ReplicationConfig>,
    peer: BoxName,
    timing: ReplicationTiming,
    shutdown: watch::Receiver<bool>,
    reported: Reported,
    rejections: BTreeSet<String>,
    reported_seed_wait: bool,
}

pub(super) async fn follow(
    state: AppState,
    config: Arc<ReplicationConfig>,
    peer: BoxName,
    shutdown: watch::Receiver<bool>,
) {
    let timing = state.replication_timing;
    let mut follower = Follower {
        state,
        config,
        peer,
        timing,
        shutdown,
        reported: Reported::Nothing,
        rejections: BTreeSet::new(),
        reported_seed_wait: false,
    };
    let mut delay = timing.retry_delay_min;
    loop {
        let end = follower.session().await;
        // Claims live only as long as the stream that reports them.
        follower.state.task_claims.remove_peer(&follower.peer);
        // A lost connection retries soon; only repeated failures back off.
        if follower.reported == Reported::Following {
            delay = timing.retry_delay_min;
        }
        let wait = match end {
            SessionEnd::Shutdown => return,
            SessionEnd::Unreachable(cause) => {
                follower.report_unreachable(&cause);
                let wait = delay;
                delay = delay.saturating_mul(2).min(timing.retry_delay_max);
                wait
            }
            SessionEnd::Incompatible(cause) => {
                follower.report(Reported::Incompatible(cause));
                delay = timing.retry_delay_min;
                timing.incompatible_retry_delay
            }
            SessionEnd::Failed(cause) => {
                follower.report(Reported::Failed(cause));
                let wait = delay;
                delay = delay.saturating_mul(2).min(timing.retry_delay_max);
                wait
            }
        };
        tokio::select! {
            biased;
            _ = follower.shutdown.wait_for(|stopping| *stopping) => return,
            () = tokio::time::sleep(wait) => {}
        }
    }
}

impl Follower {
    /// Connects, opens the change stream before the first pull so that no change falls between
    /// them, and keeps the peer's state merged until the connection ends.
    async fn session(&mut self) -> SessionEnd {
        let mut client = match self.connect().await {
            Ok(client) => client,
            Err(cause) => return SessionEnd::Unreachable(cause),
        };
        let mut notices = match client
            .watch_replica_changes(pb::WatchReplicaChangesRequest {
                box_name: self.config.box_name().to_string(),
            })
            .await
        {
            Ok(response) => response.into_inner(),
            Err(status) => return classify(&status),
        };
        let silence_max = self.timing.silence_max;
        match next_notice(&mut notices, silence_max).await {
            Ok(notice) => {
                self.receive(notice);
            }
            Err(end) => return end,
        }
        if let Err(end) = self.pull(&mut client).await {
            return end;
        }
        self.report(Reported::Following);
        let mut safety = tokio::time::interval_at(
            tokio::time::Instant::now() + self.timing.safety_pull_interval,
            self.timing.safety_pull_interval,
        );
        safety.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut shutdown = self.shutdown.clone();
        loop {
            let pull = tokio::select! {
                biased;
                _ = shutdown.wait_for(|stopping| *stopping) => return SessionEnd::Shutdown,
                notice = next_notice(&mut notices, silence_max) => match notice {
                    Ok(notice) => self.receive(notice),
                    Err(end) => return end,
                },
                _ = safety.tick() => true,
            };
            if pull && let Err(end) = self.pull(&mut client).await {
                return end;
            }
        }
    }

    /// Applies a notice and returns whether it calls for a pull.
    fn receive(&self, notice: Notice) -> bool {
        match notice {
            Notice::Heartbeat => false,
            Notice::Changed => true,
            Notice::Claims(claims) => {
                self.state.task_claims.replace_peer(&self.peer, claims);
                false
            }
        }
    }

    async fn connect(&self) -> Result<Client, String> {
        let path = self.config.peer_socket_path(&self.peer);
        let endpoint = LocalEndpoint::from_socket_path(&path).map_err(|error| error.to_string())?;
        let channel = endpoint
            .connect(CONNECT_TIMEOUT, REQUEST_TIMEOUT)
            .await
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let interceptor = PeerRequest {
            box_name: tonic::metadata::MetadataValue::try_from(self.config.box_name().as_ref())
                .map_err(|error| error.to_string())?,
        };
        Ok(
            ReplicationServiceClient::with_interceptor(channel, interceptor)
                .max_decoding_message_size(RESPONSE_BYTES_MAX),
        )
    }

    async fn pull(&mut self, client: &mut Client) -> Result<(), SessionEnd> {
        let response = client
            .get_replica_state(pb::GetReplicaStateRequest {
                box_name: self.config.box_name().to_string(),
            })
            .await
            .map_err(|status| classify(&status))?
            .into_inner();
        let peer_state = decode_get_replica_state_response(response)
            .map_err(|error| SessionEnd::Failed(error.to_string()))?;
        if peer_state.seed_pending
            && self.config.seed_from() == Some(&self.peer)
            && !self.reported_seed_wait
        {
            self.reported_seed_wait = true;
            tracing::warn!(
                peer = %self.peer,
                "the seed peer waits for a seed itself, so the first sync cannot replace legacy rows; set seed_from on one box only"
            );
        }
        let outcome = {
            let _mutation_guard = self.state.mutations.lock().await;
            merge_peer_replica::execute(
                MergePeerReplica {
                    peer: &self.peer,
                    state: &peer_state,
                    config: &self.config,
                },
                &self.state.replica,
            )
            .await
        };
        match outcome {
            Ok(outcome) => {
                self.apply(outcome);
                Ok(())
            }
            Err(error @ MergePeerReplicaError::UnexpectedPeer { .. }) => {
                Err(SessionEnd::Incompatible(error.to_string()))
            }
            Err(error @ MergePeerReplicaError::Store(_)) => {
                Err(SessionEnd::Failed(format!("{error:#}")))
            }
        }
    }

    fn apply(&mut self, outcome: MergeOutcome) {
        if outcome.registry_changed {
            self.state.task_directories_changed.notify_one();
        }
        if outcome.adopted > 0
            || outcome.dropped > 0
            || outcome.raised_task_sequences > 0
            || outcome.first_sync
        {
            self.state.replica_hub.publish();
            tracing::info!(
                peer = %self.peer,
                adopted = outcome.adopted,
                dropped = outcome.dropped,
                raised_task_sequences = outcome.raised_task_sequences,
                repairs = outcome.repairs,
                seeded = outcome.seeded,
                first_sync = outcome.first_sync,
                "merged peer replica state"
            );
        }
        for rejected in outcome.rejected_projects {
            self.report_rejection(&rejected);
        }
    }

    fn report_rejection(&mut self, rejected: &RejectedProject) {
        let description = format!("{rejected:?}");
        if self.rejections.insert(description) {
            tracing::warn!(
                peer = %self.peer,
                project = %rejected.id,
                collision = ?rejected.collision,
                "left out a peer project that collides with another project; rename one of them"
            );
        }
    }

    fn report_unreachable(&mut self, cause: &str) {
        if self.reported != Reported::Unreachable {
            tracing::info!(
                peer = %self.peer,
                %cause,
                "replication peer is unreachable; retrying with backoff"
            );
            self.reported = Reported::Unreachable;
        }
    }

    fn report(&mut self, reported: Reported) {
        if self.reported == reported {
            return;
        }
        match &reported {
            Reported::Following => {
                tracing::info!(peer = %self.peer, "following replication peer");
            }
            Reported::Incompatible(cause) => tracing::warn!(
                peer = %self.peer,
                %cause,
                retry_in = ?self.timing.incompatible_retry_delay,
                "replication peer cannot replicate with this release"
            ),
            Reported::Failed(cause) => {
                tracing::warn!(peer = %self.peer, %cause, "replication with peer failed; retrying");
            }
            Reported::Nothing | Reported::Unreachable => {}
        }
        self.reported = reported;
    }
}

async fn next_notice(
    notices: &mut Streaming<pb::WatchReplicaChangesResponse>,
    silence_max: Duration,
) -> Result<Notice, SessionEnd> {
    match tokio::time::timeout(silence_max, notices.message()).await {
        Err(_) => Err(SessionEnd::Unreachable(format!(
            "no message for {silence_max:?}"
        ))),
        Ok(Ok(Some(response))) => match response.event {
            Some(Event::Changed(_)) => Ok(Notice::Changed),
            Some(Event::Claims(claims)) => decode_replica_claims(claims)
                .map(Notice::Claims)
                .map_err(|error| SessionEnd::Failed(error.to_string())),
            Some(Event::Heartbeat(_)) | None => Ok(Notice::Heartbeat),
        },
        Ok(Ok(None)) => Err(SessionEnd::Unreachable(
            "the peer ended its change stream".into(),
        )),
        Ok(Err(status)) => Err(classify(&status)),
    }
}

/// Distinguishes a peer that stopped answering from one that answers but cannot replicate.
fn classify(status: &Status) -> SessionEnd {
    match status.code() {
        Code::Unavailable | Code::DeadlineExceeded | Code::Cancelled | Code::Unknown => {
            SessionEnd::Unreachable(status.message().to_string())
        }
        Code::Unimplemented => {
            SessionEnd::Incompatible("the peer's pwf-server predates replication".into())
        }
        Code::FailedPrecondition => SessionEnd::Incompatible(status.message().to_string()),
        _ => SessionEnd::Failed(format!("{:?}: {}", status.code(), status.message())),
    }
}

/// Sends the release and box metadata every product request needs.
#[derive(Clone)]
struct PeerRequest {
    box_name: tonic::metadata::MetadataValue<tonic::metadata::Ascii>,
}

impl Interceptor for PeerRequest {
    fn call(&mut self, mut request: Request<()>) -> Result<Request<()>, Status> {
        request.metadata_mut().insert(
            "pwf-client-version",
            tonic::metadata::MetadataValue::from_static(env!("CARGO_PKG_VERSION")),
        );
        request
            .metadata_mut()
            .insert(BOX_NAME_METADATA_KEY, self.box_name.clone());
        request.set_timeout(REQUEST_TIMEOUT);
        Ok(request)
    }
}

#[cfg(test)]
mod tests;
