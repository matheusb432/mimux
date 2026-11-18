use pwf_models::{change::BoxName, replication::ReplicationConfig};
use pwf_wire::replication::ReplicaState;

use super::merge::MergeOutcome;
use crate::ports::replica_store::{ReplicaStore, ReplicaStoreError};

#[derive(Debug, thiserror::Error)]
pub enum MergePeerReplicaError {
    #[error("the socket for peer {expected} reached box {actual}")]
    UnexpectedPeer { expected: BoxName, actual: BoxName },
    #[error(transparent)]
    Store(#[from] ReplicaStoreError),
}

/// Merges the state pulled from the socket of `peer` into this box's registry.
#[derive(Debug, Clone, Copy)]
pub struct MergePeerReplica<'command> {
    pub peer: &'command BoxName,
    pub state: &'command ReplicaState,
    pub config: &'command ReplicationConfig,
}

#[cqrsy::command]
pub async fn execute(
    command: MergePeerReplica<'_>,
    store: &impl ReplicaStore,
) -> Result<MergeOutcome, MergePeerReplicaError> {
    let MergePeerReplica {
        peer,
        state,
        config,
    } = command;
    if state.box_name != *peer || state.box_name == *config.box_name() {
        return Err(MergePeerReplicaError::UnexpectedPeer {
            expected: peer.clone(),
            actual: state.box_name.clone(),
        });
    }
    Ok(store
        .merge_replica(state, config.seed_from() == Some(peer))
        .await?)
}
