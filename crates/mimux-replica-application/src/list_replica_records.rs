use anyhow::Context as _;
use mimux_replica_models::{RecordEnvelope, RecordPage, ReplicaSyncRevision};

use crate::ports::{RecordKindReads, ReplicaDb, ReplicaStore as _, ReplicaTransaction as _};

/// Bounds the records one page reads.
pub const REPLICA_RECORDS_READ_MAX: usize = 256;

#[derive(Debug)]
pub struct ListReplicaRecords {
    /// The revision the reader holds records through.
    pub after: ReplicaSyncRevision,
    /// The last revision the store had committed when the reader asked, which bounds the page so
    /// that a write committing meanwhile waits for the next one.
    pub through: ReplicaSyncRevision,
}

/// Reads the records that changed after `after`, in change order, with their values as they
/// stand now, in one read so the values agree with the versions beside them. A record of a kind
/// this build does not register, such as one a newer peer's module wrote and an older build
/// kept, reads as its tombstone.
#[cqrsy::query]
pub async fn execute<D: ReplicaDb, K: RecordKindReads<D::ReadTransaction>>(
    query: ListReplicaRecords,
    db: &D,
    kinds: &K,
) -> anyhow::Result<RecordPage> {
    let store = db.replica_store();
    let mut tx = db
        .begin_read()
        .await
        .context("starting the replica records read")?;
    let changed = store
        .changed_records(
            query.after,
            query.through,
            REPLICA_RECORDS_READ_MAX,
            &mut tx,
        )
        .await?;
    let full = changed.len() == REPLICA_RECORDS_READ_MAX;
    let mut page = Vec::with_capacity(changed.len());
    for record in changed {
        // A record whose aggregate is gone reads as its tombstone.
        let value = if record.deleted
            || !kinds
                .kinds()
                .iter()
                .any(|spec| spec.name == record.name.kind)
        {
            None
        } else {
            kinds.read(&record.name, &mut tx).await?
        };
        page.push(RecordEnvelope {
            name: record.name,
            version: record.version,
            sync_rev: record.sync_rev,
            value,
        });
    }
    tx.rollback()
        .await
        .context("ending the replica records read")?;
    let through = if full {
        page.last().map_or(query.through, |record| record.sync_rev)
    } else {
        query.through
    };
    RecordPage::try_new(page, through).context("ordering a replica records page")
}
