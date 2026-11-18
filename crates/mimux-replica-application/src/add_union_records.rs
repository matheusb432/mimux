use anyhow::Context as _;
use mimux_replica_models::{RecordEnvelope, RecordName, ReplicaApplyRefusal};

use crate::ports::{RecordKindWrites, ReplicaDb, ReplicaTransaction as _};

#[derive(Debug)]
pub struct AddUnionRecords {
    /// The other box's records of union kinds this box lacks, as planning a join finds them.
    pub records: Vec<RecordEnvelope>,
    /// Adds the records only to find what this box refuses, then undoes them.
    pub rehearse: bool,
}

#[derive(Debug)]
pub struct AddedUnionRecords<A> {
    pub applied: Vec<(RecordName, A)>,
    /// The records this box refused, such as a device whose credential another device here holds.
    pub refused: Vec<(RecordName, ReplicaApplyRefusal)>,
    /// Whether the records stand: none was refused and this was no rehearsal.
    pub committed: bool,
}

/// Adds the other box's records of union kinds, such as its paired devices, to this box as local
/// edits, each stamped with a new version of this box, so both boxes hold them once they join.
/// The records stand together or not at all: when this box refuses any, or the call only
/// rehearses, every one is undone and the refusals are reported.
#[cqrsy::command]
pub async fn execute<D: ReplicaDb, K: RecordKindWrites<D::Transaction>>(
    command: AddUnionRecords,
    db: &D,
    kinds: &K,
) -> anyhow::Result<AddedUnionRecords<K::Applied>> {
    let mut tx = db
        .begin_write()
        .await
        .context("starting to add the other box's records")?;
    let mut result = AddedUnionRecords {
        applied: Vec::new(),
        refused: Vec::new(),
        committed: false,
    };
    for record in command.records {
        tx.savepoint().await?;
        match kinds
            .apply(&record.name, record.value.as_ref(), None, &mut tx)
            .await
        {
            Ok(Ok(applied)) => {
                tx.release_savepoint().await?;
                result.applied.push((record.name, applied));
            }
            Ok(Err(refusal)) => {
                tx.rollback_to_savepoint().await?;
                result.refused.push((record.name, refusal));
            }
            Err(error) => {
                tx.rollback_to_savepoint().await?;
                return Err(error.context(format!("adding {}", record.name)));
            }
        }
    }
    if command.rehearse || !result.refused.is_empty() {
        tx.rollback().await.context("undoing the added records")?;
        return Ok(result);
    }
    tx.commit().await.context("committing the added records")?;
    result.committed = true;
    Ok(result)
}
