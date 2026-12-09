use anyhow::Context as _;
use mimux_replica_models::{MachineName, ReplicaWallTime};

use crate::ports::{ReplicaDb, ReplicaStore as _, ReplicaTransaction as _};

#[derive(Debug)]
pub struct JoinReplicaPeer {
    pub peer: MachineName,
    pub now: ReplicaWallTime,
}

/// Starts replicating `peer`, which this box's observers pull from the start.
#[cqrsy::command]
pub async fn execute<D: ReplicaDb>(command: JoinReplicaPeer, db: &D) -> anyhow::Result<()> {
    let mut tx = db.begin_write().await.context("starting a replica join")?;
    db.replica_store()
        .join_peer(&command.peer, command.now, &mut tx)
        .await?;
    tx.commit().await.context("committing a replica join")
}
