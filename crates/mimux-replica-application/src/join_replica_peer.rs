use anyhow::Context as _;
use mimux_replica_models::MachineName;

use crate::ports::{ReplicaDb, ReplicaStore as _, ReplicaTransaction as _};

#[derive(Debug)]
pub struct JoinReplicaPeer {
    pub peer: MachineName,
    pub now_unix_millis: i64,
}

/// Starts replicating `peer`, which this box's observers pull from the start.
#[cqrsy::command]
pub async fn execute<D: ReplicaDb>(command: JoinReplicaPeer, db: &D) -> anyhow::Result<()> {
    let mut tx = db.begin_write().await.context("starting a replica join")?;
    db.replica_store()
        .join_peer(&command.peer, command.now_unix_millis, &mut tx)
        .await?;
    tx.commit().await.context("committing a replica join")
}
