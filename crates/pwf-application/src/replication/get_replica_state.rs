use pwf_models::{change::BoxName, replication::ReplicationConfig};
use pwf_wire::replication::ReplicaState;

use crate::ports::replica_store::{ReplicaStore, ReplicaStoreError};

#[derive(Debug, thiserror::Error)]
pub enum GetReplicaStateError {
    #[error("this box has no replication configuration")]
    NotConfigured,
    #[error("box {box_name} requested its own replica state")]
    OwnBox { box_name: BoxName },
    #[error(transparent)]
    Store(#[from] ReplicaStoreError),
}

/// Asks for this box's replicated state on behalf of the peer `requester`.
#[derive(Debug, Clone, Copy)]
pub struct GetReplicaState<'request> {
    pub requester: &'request BoxName,
    /// This box's replication configuration; standalone boxes serve no state.
    pub config: Option<&'request ReplicationConfig>,
}

#[cqrsy::query]
pub async fn execute(
    query: GetReplicaState<'_>,
    store: &impl ReplicaStore,
) -> Result<ReplicaState, GetReplicaStateError> {
    let config = query.config.ok_or(GetReplicaStateError::NotConfigured)?;
    if query.requester == config.box_name() {
        return Err(GetReplicaStateError::OwnBox {
            box_name: query.requester.clone(),
        });
    }
    let local = store.read_replica().await?;
    Ok(ReplicaState {
        box_name: config.box_name().clone(),
        seed_pending: config
            .seed_from()
            .is_some_and(|seed| !local.first_synced_peers.contains(seed)),
        entries: local.entries,
        task_sequences: local.task_sequences,
    })
}
