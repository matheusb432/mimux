use anyhow::Context as _;
use mimux_replica_models::{
    MachineName, RecordEnvelope, RecordName, ReplicaApplyRefusal, ReplicaSyncRevision,
};

use crate::{
    kind_order::{KindOrder, unknown_kind},
    plan_replica_join::{self, PlanReplicaJoin},
    ports::{RecordKindWrites, ReplicaDb, ReplicaStore, ReplicaTransaction},
};

#[derive(Debug)]
pub struct AdoptReplicaRecords {
    /// The box whose records this box takes.
    pub peer: MachineName,
    /// Every record the peer holds.
    pub peer_records: Vec<RecordEnvelope>,
    /// Every record this box holds.
    pub held_records: Vec<RecordEnvelope>,
    /// Takes the records only to find what this box refuses, then undoes it.
    pub rehearse: bool,
    pub now_unix_millis: i64,
}

#[derive(Debug)]
pub struct AdoptedReplicaRecords<A> {
    pub applied: Vec<(RecordName, A)>,
    /// How many of this box's own records it deleted, as the peer lacks them.
    pub deleted: usize,
    pub refused: Vec<(RecordName, ReplicaApplyRefusal)>,
    pub sync_rev: ReplicaSyncRevision,
    /// Whether this box took the records and joined the peer, which it does only when it
    /// refused no record and this was no rehearsal.
    pub committed: bool,
}

/// One write of the adoption.
enum Adoption {
    /// A peer's record, which replaces this box's at the peer's version.
    Take(RecordEnvelope),
    /// One of this box's records the peer lacks, which this box deletes as a local delete.
    Delete(RecordName),
}

impl Adoption {
    const fn name(&self) -> &RecordName {
        match self {
            Self::Take(record) => &record.name,
            Self::Delete(name) => name,
        }
    }
}

/// Makes this box a copy of the peer's records: this box's records that name the same thing as
/// one of the peer's take its key, so their rows keep their IDs here; every record of the peer's
/// replaces this box's at the peer's version, whatever this box held; and this box deletes the
/// records the peer lacks of the kinds a join replaces. Writes that wait on one another, such as
/// a project whose directory a deleted one held, run again until a pass makes no progress. It all
/// happens in one transaction, which this box undoes when it refuses any write or only
/// rehearses, reporting the refusals; otherwise it joins the peer.
#[cqrsy::command]
pub async fn execute<D: ReplicaDb, K: RecordKindWrites<D::Transaction>>(
    command: AdoptReplicaRecords,
    db: &D,
    kinds: &K,
) -> anyhow::Result<AdoptedReplicaRecords<K::Applied>> {
    let order = KindOrder::new(kinds.kinds());
    let plan = plan_replica_join::execute(
        PlanReplicaJoin {
            source: &command.peer_records,
            copy: &command.held_records,
        },
        kinds,
    )?;
    let mut deletions = plan.deletions;
    // Dependents go before what they reference.
    deletions.sort_by_key(|name| std::cmp::Reverse(order.rank(&name.kind)));
    let mut takes: Vec<_> = command
        .peer_records
        .into_iter()
        .filter(|record| record.value.is_some())
        .collect();
    takes.sort_by_key(|record| (order.rank(&record.name.kind), record.sync_rev));
    let store = db.replica_store();
    let mut tx = db
        .begin_write()
        .await
        .context("starting the replica adoption")?;
    store.begin_applying(&mut tx).await?;
    for rename in &plan.renames {
        kinds.rename_key(rename, &mut tx).await?;
        let held = RecordName {
            kind: rename.kind.clone(),
            key: rename.held.clone(),
        };
        store.forget_record(&held, &mut tx).await?;
    }
    kinds.prepare_adoption(&mut tx).await?;
    let mut result = AdoptedReplicaRecords {
        applied: Vec::new(),
        deleted: 0,
        refused: Vec::new(),
        sync_rev: ReplicaSyncRevision::default(),
        committed: false,
    };
    let mut pending: Vec<Adoption> = takes
        .into_iter()
        .map(Adoption::Take)
        .chain(deletions.into_iter().map(Adoption::Delete))
        .collect();
    // Each pass that writes something leaves fewer pending, so the passes end.
    loop {
        let pending_count = pending.len();
        let mut refused = Vec::new();
        for adoption in pending {
            let written = if order.rank(&adoption.name().kind).is_some() {
                write(&store, kinds, &mut tx, &adoption).await?
            } else {
                Err(ReplicaApplyRefusal::Unreadable(unknown_kind(
                    &adoption.name().kind,
                )))
            };
            match written {
                Ok(applied) => {
                    result.deleted += usize::from(matches!(adoption, Adoption::Delete(_)));
                    result.applied.push((adoption.name().clone(), applied));
                }
                Err(refusal) => refused.push((adoption, refusal)),
            }
        }
        if refused.is_empty() || refused.len() == pending_count {
            result.refused = refused
                .into_iter()
                .map(|(adoption, refusal)| (adoption.name().clone(), refusal))
                .collect();
            break;
        }
        pending = refused.into_iter().map(|(adoption, _)| adoption).collect();
    }
    if command.rehearse || !result.refused.is_empty() {
        tx.rollback()
            .await
            .context("undoing the replica adoption")?;
        return Ok(result);
    }
    store.end_applying(&mut tx).await?;
    store
        .join_peer(&command.peer, command.now_unix_millis, &mut tx)
        .await?;
    result.sync_rev = store.sync_rev(&mut tx).await?;
    tx.commit()
        .await
        .context("committing the replica adoption")?;
    result.committed = true;
    Ok(result)
}

/// Makes one write within its own savepoint, which a refusal undoes.
async fn write<T: ReplicaTransaction, S: ReplicaStore, K: RecordKindWrites<T>>(
    store: &S,
    kinds: &K,
    tx: &mut T,
    adoption: &Adoption,
) -> anyhow::Result<Result<K::Applied, ReplicaApplyRefusal>> {
    let (value, version) = match adoption {
        Adoption::Take(record) => {
            store.receive_clock(record.version.hlc, tx).await?;
            (record.value.as_ref(), Some(&record.version))
        }
        Adoption::Delete(_) => (None, None),
    };
    tx.savepoint().await?;
    let applied = match kinds.apply(adoption.name(), value, version, tx).await {
        Ok(applied) => applied,
        Err(error) => {
            tx.rollback_to_savepoint().await?;
            return Err(error.context(format!("adopting {}", adoption.name())));
        }
    };
    if applied.is_err() {
        tx.rollback_to_savepoint().await?;
        return Ok(applied);
    }
    tx.release_savepoint().await?;
    match adoption {
        Adoption::Take(record) => {
            store
                .put_record_version(&record.name, &record.version, false, tx)
                .await?;
        }
        Adoption::Delete(name) => store.stamp(name, true, tx).await?,
    }
    Ok(applied)
}
