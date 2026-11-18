use anyhow::Context as _;
use mimux_replica_models::MachineName;

use crate::ports::{ReplicaDb, ReplicaStore as _, ReplicaTransaction as _};

#[derive(Debug)]
pub struct LeaveReplicaPeer {
    pub peer: MachineName,
}

/// Stops replicating `peer` on this box only, keeping every module's records as they are;
/// returns whether this box had joined it.
#[cqrsy::command]
pub async fn execute<D: ReplicaDb>(command: LeaveReplicaPeer, db: &D) -> anyhow::Result<bool> {
    let mut tx = db.begin_write().await.context("leaving a replica peer")?;
    let left = db
        .replica_store()
        .leave_peer(&command.peer, &mut tx)
        .await?;
    tx.commit().await.context("committing a replica leave")?;
    Ok(left)
}
