use anyhow::Context as _;
use mimux_replica_models::{RecordName, ReplicaApplyRefusal, ReplicaSyncRevision};

use crate::{
    apply_replica_records::{AppliedReplicaRecords, Applier},
    kind_order::KindOrder,
    ports::{RecordKindWrites, ReplicaDb, ReplicaStore as _, ReplicaTransaction as _},
};

#[derive(Debug)]
pub struct RetryParkedReplicaRecords {
    pub now_unix_millis: i64,
}

#[derive(Debug)]
pub struct RetriedReplicaRecords<A> {
    /// Each record that changed here, with what it changed beyond itself.
    pub applied: Vec<(RecordName, A)>,
    /// The records that still wait, with why.
    pub parked: Vec<(RecordName, ReplicaApplyRefusal)>,
    /// The last place in this box's change sequence after the retry.
    pub sync_rev: ReplicaSyncRevision,
}

/// Tries the parked records again between a peer's pages, since a change here may have made
/// room for one, this box's clock caught up with one, or an upgrade taught this box to read one.
/// A tombstone of a record something here still references waits on for the peer's next page,
/// which tells whether more follow.
#[cqrsy::command]
pub async fn execute<D: ReplicaDb, K: RecordKindWrites<D::Transaction>>(
    command: RetryParkedReplicaRecords,
    db: &D,
    kinds: &K,
) -> anyhow::Result<RetriedReplicaRecords<K::Applied>> {
    let order = KindOrder::new(kinds.kinds());
    let store = db.replica_store();
    let mut tx = db
        .begin_write()
        .await
        .context("starting to retry parked replica records")?;
    store.begin_applying(&mut tx).await?;
    let mut retried = AppliedReplicaRecords::default();
    Applier {
        store: &store,
        kinds,
        order: &order,
        caught_up: false,
        now_unix_millis: command.now_unix_millis,
    }
    .retry_parked(&mut tx, &mut retried)
    .await?;
    store.end_applying(&mut tx).await?;
    let sync_rev = store.sync_rev(&mut tx).await?;
    tx.commit()
        .await
        .context("committing the retried replica records")?;
    Ok(RetriedReplicaRecords {
        applied: retried.applied,
        parked: retried.parked,
        sync_rev,
    })
}
