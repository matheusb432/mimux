use std::collections::HashSet;

use anyhow::Context as _;
use mimux_replica_models::{
    RecordKindMerge, RecordName, ReplicaStoreIncarnation, ReplicaSyncRevision,
};

use crate::{
    kind_order::KindOrder,
    ports::{
        RecordKindReads, ReplicaDb, ReplicaStore as _, ReplicaStoreIdentity,
        ReplicaTransaction as _,
    },
};

#[derive(Debug)]
pub struct OpenReplicaStore {
    /// The incarnation a store that starts another life takes.
    pub fresh_incarnation: ReplicaStoreIncarnation,
}

#[derive(Debug, Eq, PartialEq)]
pub struct OpenedReplicaStore {
    pub identity: ReplicaStoreIdentity,
    /// The live records that had no current version and took one.
    pub records_stamped: usize,
    /// The records whose aggregate no longer exists and became tombstones.
    pub records_tombstoned: usize,
}

/// Opens the replica store once this machine's name is recorded: starts it when the database has
/// none, then stamps every live record without a current version, or every live record but
/// those of union kinds, which the target of an import keeps, when an import replaced the store,
/// and tombstones every recorded record of a registered kind whose aggregate is gone. The
/// triggers keep records current afterwards; this covers the first start, imports, and anything
/// written while the triggers were inert.
#[cqrsy::command]
pub async fn execute<D: ReplicaDb, K: RecordKindReads<D::Transaction>>(
    command: OpenReplicaStore,
    db: &D,
    kinds: &K,
) -> anyhow::Result<OpenedReplicaStore> {
    let order = KindOrder::new(kinds.kinds());
    let store = db.replica_store();
    let mut tx = db
        .begin_write()
        .await
        .context("starting the replica store's opening")?;
    store.start(command.fresh_incarnation, &mut tx).await?;
    let restamp = store.restamp_marked(&mut tx).await?;
    let live: HashSet<RecordName> = kinds.live_records(&mut tx).await?.into_iter().collect();
    let recorded = store.records(&mut tx).await?;
    let recorded_live: HashSet<&RecordName> = recorded
        .iter()
        .filter(|record| !record.deleted)
        .map(|record| &record.name)
        .collect();
    let mut stamps: Vec<(RecordName, bool)> = live
        .iter()
        .filter(|name| {
            let union = order.merge(&name.kind) == Some(RecordKindMerge::Union);
            (restamp && !union) || !recorded_live.contains(name)
        })
        .map(|name| (name.clone(), false))
        .collect();
    let records_stamped = stamps.len();
    let gone: Vec<(RecordName, bool)> = recorded
        .iter()
        .filter(|record| {
            !record.deleted
                && order.rank(&record.name.kind).is_some()
                && !live.contains(&record.name)
        })
        .map(|record| (record.name.clone(), true))
        .collect();
    let records_tombstoned = gone.len();
    // A stable order keeps the change sequence the same for the same database.
    stamps.sort();
    stamps.extend(gone);
    store.stamp_all(&stamps, &mut tx).await?;
    store.clear_restamp(&mut tx).await?;
    let identity = store
        .identity(&mut tx)
        .await?
        .context("the replica store disappeared while opening")?;
    tx.commit()
        .await
        .context("committing the replica store's opening")?;
    Ok(OpenedReplicaStore {
        identity,
        records_stamped,
        records_tombstoned,
    })
}

impl OpenedReplicaStore {
    #[must_use]
    pub const fn sync_rev(&self) -> ReplicaSyncRevision {
        self.identity.sync_rev
    }
}
