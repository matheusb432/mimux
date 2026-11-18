use anyhow::Context as _;
use mimux_replica_models::{
    MachineName, REPLICA_CLOCK_LEAD_MAX, RecordEnvelope, RecordName, RecordPage,
    ReplicaApplyRefusal, ReplicaCursor, ReplicaStoreIncarnation, ReplicaSyncRevision,
};

use crate::{
    kind_order::{KindOrder, unknown_kind},
    ports::{ParkedRecord, RecordKindWrites, ReplicaDb, ReplicaStore, ReplicaTransaction},
};

#[derive(Debug)]
pub struct ApplyReplicaRecords {
    pub peer: MachineName,
    /// The incarnation of the peer's store the page belongs to.
    pub incarnation: ReplicaStoreIncarnation,
    pub page: RecordPage,
    /// Whether this box holds every record the peer had committed once the page applies, which
    /// decides whether a tombstone of a record something here references may wait for the
    /// records that drop the reference.
    pub caught_up: bool,
    pub now_unix_millis: i64,
}

#[derive(Debug)]
pub struct AppliedReplicaRecords<A> {
    /// Each record that changed here, with what it changed beyond itself.
    pub applied: Vec<(RecordName, A)>,
    /// The records that wait to apply, with why.
    pub parked: Vec<(RecordName, ReplicaApplyRefusal)>,
    /// The tombstones that lost to a reference here once caught up, whose records this box
    /// stamped again.
    pub kept: Vec<RecordName>,
    /// The last place in this box's change sequence after the page.
    pub sync_rev: ReplicaSyncRevision,
    /// Whether this box still replicates the peer; one that left it meanwhile stops pulling.
    pub peer_held: bool,
}

impl<A> Default for AppliedReplicaRecords<A> {
    fn default() -> Self {
        Self {
            applied: Vec::new(),
            parked: Vec::new(),
            kept: Vec::new(),
            sync_rev: ReplicaSyncRevision::default(),
            peer_held: false,
        }
    }
}

/// What became of one record.
enum Outcome<A> {
    /// This box held it at that version or later.
    Held,
    Applied(A),
    /// A tombstone that lost to a reference here; the record lives on.
    Kept,
    Parked(ReplicaApplyRefusal),
}

/// Applies a page of `peer`'s records: each one newer than what this box holds replaces it at
/// the peer's version, values before tombstones and each in the order of what it references; then
/// the records parked earlier try again, and the peer's cursor moves past the page, all in one
/// transaction. A record whose reference has not arrived, that clashes with another record here,
/// whose version runs too far ahead of this box's clock, or that this build cannot read waits
/// parked, holding back no other record. A tombstone of a record something here still references
/// waits parked too while more of the peer's records follow, since a later one may drop the
/// reference; once caught up it loses, and the record is stamped again so the peer takes it back.
#[cqrsy::command]
pub async fn execute<D: ReplicaDb, K: RecordKindWrites<D::Transaction>>(
    command: ApplyReplicaRecords,
    db: &D,
    kinds: &K,
) -> anyhow::Result<AppliedReplicaRecords<K::Applied>> {
    let order = KindOrder::new(kinds.kinds());
    let through = command.page.through();
    let (mut values, mut tombstones): (Vec<_>, Vec<_>) = command
        .page
        .into_records()
        .into_iter()
        .partition(|record| record.value.is_some());
    // A kind this build does not register sorts last; it parks without applying.
    values.sort_by_key(|record| {
        (
            order.rank(&record.name.kind).unwrap_or(usize::MAX),
            record.sync_rev,
        )
    });
    tombstones.sort_by_key(|record| {
        (
            std::cmp::Reverse(order.rank(&record.name.kind).unwrap_or(usize::MAX)),
            record.sync_rev,
        )
    });

    let store = db.replica_store();
    let mut tx = db
        .begin_write()
        .await
        .context("starting a replica page's application")?;
    store.begin_applying(&mut tx).await?;
    let mut result = AppliedReplicaRecords::default();
    let applier = Applier {
        store: &store,
        kinds,
        order: &order,
        caught_up: command.caught_up,
        now_unix_millis: command.now_unix_millis,
    };
    for record in values.into_iter().chain(tombstones) {
        let name = record.name.clone();
        let outcome = applier.apply(&mut tx, record).await?;
        result.record(name, outcome);
    }
    applier.retry_parked(&mut tx, &mut result).await?;
    store.end_applying(&mut tx).await?;
    result.peer_held = store
        .put_peer_cursor(
            &command.peer,
            ReplicaCursor {
                incarnation: command.incarnation,
                sync_rev: through,
            },
            command.now_unix_millis,
            &mut tx,
        )
        .await?;
    result.sync_rev = store.sync_rev(&mut tx).await?;
    tx.commit()
        .await
        .context("committing a replica page's application")?;
    Ok(result)
}

impl<A> AppliedReplicaRecords<A> {
    fn record(&mut self, name: RecordName, outcome: Outcome<A>) {
        match outcome {
            Outcome::Held => {}
            Outcome::Applied(applied) => self.applied.push((name, applied)),
            Outcome::Kept => self.kept.push(name),
            Outcome::Parked(refusal) => self.parked.push((name, refusal)),
        }
    }
}

/// What applying one record reads and writes through.
pub(crate) struct Applier<'apply, S, K> {
    pub(crate) store: &'apply S,
    pub(crate) kinds: &'apply K,
    pub(crate) order: &'apply KindOrder<'apply>,
    pub(crate) caught_up: bool,
    pub(crate) now_unix_millis: i64,
}

impl<S: ReplicaStore, K> Applier<'_, S, K> {
    async fn apply<T: ReplicaTransaction>(
        &self,
        tx: &mut T,
        record: RecordEnvelope,
    ) -> anyhow::Result<Outcome<K::Applied>>
    where
        K: RecordKindWrites<T>,
    {
        if self.order.rank(&record.name.kind).is_none() {
            let refusal = ReplicaApplyRefusal::Unreadable(unknown_kind(&record.name.kind));
            return self.park(tx, &record, refusal).await;
        }
        // A reading this far ahead would carry into every version this box stamps after it.
        if record
            .version
            .hlc
            .leads(self.now_unix_millis, REPLICA_CLOCK_LEAD_MAX)
        {
            return self
                .park(tx, &record, ReplicaApplyRefusal::ClockAhead)
                .await;
        }
        self.store.receive_clock(record.version.hlc, tx).await?;
        let held = self.store.record_version(&record.name, tx).await?;
        if !record.version.supersedes(held.as_ref()) {
            self.store.unpark(&record.name, tx).await?;
            return Ok(Outcome::Held);
        }
        tx.savepoint().await?;
        let applied = match self
            .kinds
            .apply(
                &record.name,
                record.value.as_ref(),
                Some(&record.version),
                tx,
            )
            .await
        {
            Ok(applied) => applied,
            Err(error) => {
                tx.rollback_to_savepoint().await?;
                return Err(error.context(format!("applying {}", record.name)));
            }
        };
        match applied {
            Ok(applied) => {
                tx.release_savepoint().await?;
                self.store
                    .put_record_version(&record.name, &record.version, record.value.is_none(), tx)
                    .await?;
                self.store.unpark(&record.name, tx).await?;
                Ok(Outcome::Applied(applied))
            }
            Err(ReplicaApplyRefusal::Referenced) if self.caught_up && record.value.is_none() => {
                tx.rollback_to_savepoint().await?;
                self.store.stamp(&record.name, false, tx).await?;
                self.store.unpark(&record.name, tx).await?;
                Ok(Outcome::Kept)
            }
            Err(refusal) => {
                tx.rollback_to_savepoint().await?;
                self.park(tx, &record, refusal).await
            }
        }
    }

    async fn park<T: ReplicaTransaction, A>(
        &self,
        tx: &mut T,
        record: &RecordEnvelope,
        refusal: ReplicaApplyRefusal,
    ) -> anyhow::Result<Outcome<A>> {
        let parked = ParkedRecord {
            name: record.name.clone(),
            version: record.version.clone(),
            value: record.value.clone(),
            reason: refusal.to_string(),
        };
        self.store.park(&parked, self.now_unix_millis, tx).await?;
        Ok(Outcome::Parked(refusal))
    }

    /// Tries the parked records again until a pass applies none, since one may wait for another.
    pub(crate) async fn retry_parked<T: ReplicaTransaction>(
        &self,
        tx: &mut T,
        result: &mut AppliedReplicaRecords<K::Applied>,
    ) -> anyhow::Result<()>
    where
        K: RecordKindWrites<T>,
    {
        let mut waiting: Vec<RecordEnvelope> = self
            .store
            .parked(tx)
            .await?
            .into_iter()
            .map(|parked| RecordEnvelope {
                name: parked.name,
                version: parked.version,
                sync_rev: ReplicaSyncRevision::default(),
                value: parked.value,
            })
            .collect();
        result.parked.clear();
        // Each pass that applies something leaves fewer waiting, so the passes end.
        loop {
            let waiting_count = waiting.len();
            let mut still_waiting = Vec::with_capacity(waiting_count);
            for record in waiting {
                let name = record.name.clone();
                match self.apply(tx, record.clone()).await? {
                    Outcome::Parked(refusal) => still_waiting.push((record, refusal)),
                    outcome => result.record(name, outcome),
                }
            }
            if still_waiting.is_empty() || still_waiting.len() == waiting_count {
                result.parked = still_waiting
                    .into_iter()
                    .map(|(record, refusal)| (record.name, refusal))
                    .collect();
                return Ok(());
            }
            waiting = still_waiting
                .into_iter()
                .map(|(record, _)| record)
                .collect();
        }
    }
}
