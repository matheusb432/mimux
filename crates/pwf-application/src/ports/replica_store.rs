use std::future::Future;

use pwf_wire::replication::ReplicaState;

use crate::replication::{LocalReplica, merge::MergeOutcome};

#[derive(Debug, thiserror::Error)]
#[error("cannot access replicated registry state: {0}")]
pub struct ReplicaStoreError(#[source] pub anyhow::Error);

/// Versions this box's registry writes and merges the replicated state of its peers.
///
/// Every operation first versions registry writes that have no version yet, so that a merge
/// never overwrites a local write it has not compared.
pub trait ReplicaStore: Send + Sync + 'static {
    /// Returns every replicated resource with its version, including removals.
    fn read_replica(&self) -> impl Future<Output = Result<LocalReplica, ReplicaStoreError>> + Send;

    /// Versions pending registry writes and returns how many resources they changed.
    fn record_local_changes(&self)
    -> impl Future<Output = Result<usize, ReplicaStoreError>> + Send;

    /// Merges `peer` in one transaction planned by [`crate::replication::merge::plan`],
    /// applies the result to the registry, and records the peer's first completed sync.
    /// `seed_peer` marks this box's seed peer, whose rows replace legacy rows until then.
    fn merge_replica(
        &self,
        peer: &ReplicaState,
        seed_peer: bool,
    ) -> impl Future<Output = Result<MergeOutcome, ReplicaStoreError>> + Send;
}
