//! Reports and steers this box's replication, for the host credential the CLI sends.

use mimux_replica_application::{
    get_replica_peers::{self, GetReplicaPeers},
    get_replica_report::{self, GetReplicaReport},
};
use mimux_replica_models::{
    REPLICA_FORMAT, RecordName, ReplicaAnnouncement, ReplicaApplyRefusal, ReplicaPeerState,
    ReplicaWallTime,
};
use mimux_wire::pb::{self, workspace_service_server::WorkspaceService};
use tonic::{Code, Request, Response, Status};

use super::{error_detail, logged_status};
use crate::{connections::ConnectionSecurity, state::AppState, workspace_replication::JoinError};

#[derive(Clone)]
pub(crate) struct WorkspaceApi {
    state: AppState,
    security: ConnectionSecurity,
}

impl WorkspaceApi {
    pub(crate) const fn new(state: AppState, security: ConnectionSecurity) -> Self {
        Self { state, security }
    }
}

/// Only the host credential steers replication; a paired device's credential does not.
fn require_host<T>(request: &Request<T>) -> Result<(), Status> {
    super::require_host(
        request,
        "workspace replication answers only this computer's own credential",
    )
}

fn unexpected(context: &str, error: &anyhow::Error) -> Status {
    logged_status(
        context,
        &format!("{error:#}"),
        Code::Internal,
        "workspace replication is unavailable",
        error_detail(pb::ErrorReason::Unexpected),
    )
}

#[tonic::async_trait]
impl WorkspaceService for WorkspaceApi {
    async fn get_workspace_replication(
        &self,
        request: Request<pb::GetWorkspaceReplicationRequest>,
    ) -> Result<Response<pb::GetWorkspaceReplicationResponse>, Status> {
        require_host(&request)?;
        let report = get_replica_report::execute(GetReplicaReport, &self.state.db)
            .await
            .map_err(|error| unexpected("reading replication failed", &error))?;
        let peers = get_replica_peers::execute(GetReplicaPeers, &self.state.db)
            .await
            .map_err(|error| unexpected("reading replica peers failed", &error))?;
        let states = self.state.workspace.peer_states();
        let presence = self.state.workspace.presence().peers().borrow().clone();
        let store = ReplicaAnnouncement {
            machine: report.store.machine,
            incarnation: report.store.incarnation,
            sync_rev: report.store.sync_rev,
            format: REPLICA_FORMAT,
        };
        Ok(Response::new(pb::GetWorkspaceReplicationResponse {
            store: Some((&store).into()),
            peers: peers
                .into_iter()
                .map(|peer| {
                    let state = states
                        .get(&peer.machine)
                        .cloned()
                        .unwrap_or(ReplicaPeerState::Pending);
                    pb::WorkspacePeerReplication {
                        machine: peer.machine.to_string(),
                        state: Some(encode_state(state)),
                        cursor: peer.cursor.as_ref().map(Into::into),
                        joined_at_unix_millis: Some(peer.joined_at.unix_millis()),
                        synced_at_unix_millis: peer.synced_at.map(ReplicaWallTime::unix_millis),
                        presence: presence
                            .get(&peer.machine)
                            .into_iter()
                            .flat_map(|lists| lists.values().map(Into::into))
                            .collect(),
                    }
                })
                .collect(),
            parked: report
                .parked
                .into_iter()
                .map(|(name, reason)| pb::WorkspaceParkedRecord {
                    kind: name.kind.to_string(),
                    key: name.key.as_str().to_owned(),
                    reason,
                })
                .collect(),
            tombstones: report.tombstones,
            upstream: self.state.remote_hosts.upstream().map(ToString::to_string),
        }))
    }

    async fn back_up_database(
        &self,
        request: Request<pb::BackUpDatabaseRequest>,
    ) -> Result<Response<pb::BackUpDatabaseResponse>, Status> {
        require_host(&request)?;
        let label = request.into_inner().label;
        let valid = !label.is_empty()
            && label.len() <= 32
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
        if !valid {
            return Err(Status::invalid_argument(
                "a backup label is up to 32 letters, digits, and hyphens",
            ));
        }
        let path = self
            .state
            .workspace
            .back_up(&self.state, &label)
            .await
            .map_err(|error| unexpected("backing up the database failed", &error))?;
        Ok(Response::new(pb::BackUpDatabaseResponse { path }))
    }

    async fn join_workspace(
        &self,
        request: Request<pb::JoinWorkspaceRequest>,
    ) -> Result<Response<pb::JoinWorkspaceResponse>, Status> {
        require_host(&request)?;
        let request = request.into_inner();
        let joined = self
            .state
            .workspace
            .join(&self.state, &self.security, &request.host, request.dry_run)
            .await
            .map_err(|error| join_status(&error))?;
        Ok(Response::new(pb::JoinWorkspaceResponse {
            host_changes: joined
                .host_kinds
                .into_iter()
                .map(|(kind, changes)| pb::WorkspaceHostChanges {
                    kind: kind.to_string(),
                    deleted: changes.deleted,
                    replaced: changes.replaced,
                    kept: changes.kept,
                })
                .collect(),
            refused: refused_records(joined.refused),
            local_backup: joined.local_backup,
            peer_backup: joined.peer_backup,
            joined: joined.joined,
            peer_refused: joined
                .peer_refused
                .into_iter()
                .map(|refusal| pb::WorkspaceRefusedRecord {
                    kind: refusal.kind,
                    key: refusal.key,
                    reason: refusal.reason,
                })
                .collect(),
        }))
    }

    async fn adopt_workspace(
        &self,
        request: Request<pb::AdoptWorkspaceRequest>,
    ) -> Result<Response<pb::AdoptWorkspaceResponse>, Status> {
        require_host(&request)?;
        let request = request.into_inner();
        let adopted = self
            .state
            .workspace
            .adopt(&self.state, &self.security, &request.host, request.rehearse)
            .await
            .map_err(|error| join_status(&error))?;
        let count = |count: usize| u64::try_from(count).unwrap_or(u64::MAX);
        Ok(Response::new(pb::AdoptWorkspaceResponse {
            adopted: count(adopted.adopted),
            refused: refused_records(adopted.refused),
            committed: adopted.committed,
            deleted: count(adopted.deleted),
        }))
    }

    async fn leave_workspace(
        &self,
        request: Request<pb::LeaveWorkspaceRequest>,
    ) -> Result<Response<pb::LeaveWorkspaceResponse>, Status> {
        require_host(&request)?;
        let host = request.into_inner().host;
        let left = self
            .state
            .workspace
            .leave(&self.state, &host)
            .await
            .map_err(|error| join_status(&error))?;
        Ok(Response::new(pb::LeaveWorkspaceResponse { left }))
    }

    async fn sync_workspace_peers(
        &self,
        request: Request<pb::SyncWorkspacePeersRequest>,
    ) -> Result<Response<pb::SyncWorkspacePeersResponse>, Status> {
        require_host(&request)?;
        self.state.workspace.peers_changed();
        self.state.workspace.request_sync();
        Ok(Response::new(pb::SyncWorkspacePeersResponse {}))
    }
}

fn join_status(error: &JoinError) -> Status {
    match error {
        JoinError::UnknownHost(_) => Status::invalid_argument(error.to_string()),
        JoinError::AlreadyJoined(_) => Status::failed_precondition(error.to_string()),
        JoinError::Peer(_) => Status::unavailable(error.to_string()),
        JoinError::Unexpected(error) => unexpected("joining a workspace failed", error),
    }
}

fn refused_records(
    refused: Vec<(RecordName, ReplicaApplyRefusal)>,
) -> Vec<pb::WorkspaceRefusedRecord> {
    refused
        .into_iter()
        .map(|(name, refusal)| pb::WorkspaceRefusedRecord {
            kind: name.kind.to_string(),
            key: name.key.as_str().to_owned(),
            reason: refusal.to_string(),
        })
        .collect()
}

fn encode_state(state: ReplicaPeerState) -> pb::workspace_peer_replication::State {
    use pb::workspace_peer_replication::State;
    match state {
        ReplicaPeerState::Pending => State::Pending(pb::WorkspacePeerPending {}),
        ReplicaPeerState::Synced => State::Synced(pb::WorkspacePeerSynced {}),
        ReplicaPeerState::Unreachable(reason) => State::Unreachable(reason),
        ReplicaPeerState::Unsupported(reason) => State::Unsupported(reason),
        ReplicaPeerState::Refused(reason) => State::Refused(reason),
    }
}
