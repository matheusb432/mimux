use anyhow::Context as _;
use mimux_replica_models::RecordName;

use crate::ports::{ReplicaDb, ReplicaStore as _, ReplicaStoreIdentity, ReplicaTransaction as _};

#[derive(Debug)]
pub struct GetReplicaReport;

/// What this box holds of its replication: its store, the records waiting to apply, and how
/// many tombstones it keeps.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReplicaReport {
    pub store: ReplicaStoreIdentity,
    /// Each parked record and why it waits.
    pub parked: Vec<(RecordName, String)>,
    pub tombstones: u64,
}

#[cqrsy::query]
pub async fn execute<D: ReplicaDb>(
    _query: GetReplicaReport,
    db: &D,
) -> anyhow::Result<ReplicaReport> {
    let store = db.replica_store();
    let mut tx = db
        .begin_read()
        .await
        .context("starting the replica report read")?;
    let identity = store
        .identity(&mut tx)
        .await?
        .context("the replica store has not been opened")?;
    let parked = store
        .parked(&mut tx)
        .await?
        .into_iter()
        .map(|parked| (parked.name, parked.reason))
        .collect();
    let tombstones = store
        .records(&mut tx)
        .await?
        .iter()
        .filter(|record| record.deleted)
        .count();
    tx.rollback()
        .await
        .context("ending the replica report read")?;
    Ok(ReplicaReport {
        store: identity,
        parked,
        tombstones: u64::try_from(tombstones).unwrap_or(u64::MAX),
    })
}
