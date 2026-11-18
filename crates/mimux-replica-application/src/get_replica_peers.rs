use anyhow::Context as _;

use crate::ports::{ReplicaDb, ReplicaPeer, ReplicaStore as _, ReplicaTransaction as _};

#[derive(Debug)]
pub struct GetReplicaPeers;

/// The peers this box joined, by machine name.
#[cqrsy::query]
pub async fn execute<D: ReplicaDb>(
    _query: GetReplicaPeers,
    db: &D,
) -> anyhow::Result<Vec<ReplicaPeer>> {
    let mut tx = db
        .begin_read()
        .await
        .context("starting the replica peers read")?;
    let peers = db.replica_store().peers(&mut tx).await?;
    tx.rollback()
        .await
        .context("ending the replica peers read")?;
    Ok(peers)
}
