use anyhow::Context as _;

use crate::ports::{ReplicaDb, ReplicaStore as _, ReplicaStoreIdentity, ReplicaTransaction as _};

#[derive(Debug)]
pub struct GetReplicaStore;

/// The replica store's identity and the last change it committed, which a stream announces.
#[cqrsy::query]
pub async fn execute<D: ReplicaDb>(
    _query: GetReplicaStore,
    db: &D,
) -> anyhow::Result<ReplicaStoreIdentity> {
    let mut tx = db
        .begin_read()
        .await
        .context("starting the replica store read")?;
    let identity = db
        .replica_store()
        .identity(&mut tx)
        .await?
        .context("the replica store has not been opened")?;
    tx.rollback()
        .await
        .context("ending the replica store read")?;
    Ok(identity)
}
