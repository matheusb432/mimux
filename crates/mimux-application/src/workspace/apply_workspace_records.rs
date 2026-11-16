use anyhow::Context as _;
use mimux_models::{
    MachineName,
    workspace::{
        EncodedWorkspaceRecord, UnreadWorkspaceRecord, WORKSPACE_CLOCK_LEAD_MAX, WorkspaceCursor,
        WorkspaceRecord, WorkspaceRecordId, WorkspaceRecordKind, WorkspaceRecordPage,
        WorkspaceStoreIncarnation, WorkspaceSyncRevision,
    },
};
use mimux_wire::pb;
use prost::Message as _;

use super::workspace_store::{WorkspaceApplied, WorkspaceApplyRefusal, WorkspaceStore};
use crate::ports::app_db::{AppDb, AppDbTransaction};

#[derive(Debug)]
pub struct ApplyWorkspaceRecords {
    pub peer: MachineName,
    /// The incarnation of the peer's store the page belongs to.
    pub incarnation: WorkspaceStoreIncarnation,
    pub page: WorkspaceRecordPage,
    /// The page's records this build cannot read, which wait parked for an upgrade.
    pub unread: Vec<UnreadWorkspaceRecord>,
    /// Whether this box holds every record the peer had committed once the page applies, which
    /// decides whether a tombstone of a record something here references may wait for the
    /// records that drop the reference.
    pub caught_up: bool,
    pub now_unix_millis: i64,
}

#[derive(Debug, Default)]
pub struct AppliedWorkspaceRecords {
    /// Each record that changed here, with what it changed beyond itself.
    pub applied: Vec<(WorkspaceRecordKind, WorkspaceApplied)>,
    /// The records that wait to apply, with why.
    pub parked: Vec<(WorkspaceRecordId, WorkspaceApplyRefusal)>,
    /// The tombstones that lost to a reference here once caught up, whose records this box
    /// stamped again.
    pub kept: Vec<WorkspaceRecordId>,
    /// The last place in this box's change sequence after the page.
    pub sync_rev: WorkspaceSyncRevision,
    /// Whether this box still replicates the peer; one that left it meanwhile stops pulling.
    pub peer_held: bool,
}

/// What became of one record.
enum Outcome {
    /// This box held it at that version or later.
    Held,
    Applied(WorkspaceApplied),
    /// A tombstone that lost to a reference here; the record lives on.
    Kept,
    Parked(WorkspaceApplyRefusal),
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
pub async fn execute(
    command: ApplyWorkspaceRecords,
    db: &impl AppDb,
) -> anyhow::Result<AppliedWorkspaceRecords> {
    let through = command.page.through();
    let (mut values, mut tombstones): (Vec<_>, Vec<_>) = command
        .page
        .into_records()
        .into_iter()
        .partition(|record| record.value().is_some());
    values.sort_by_key(|record| (record.id().kind(), record.sync_rev()));
    tombstones.sort_by_key(|record| (std::cmp::Reverse(record.id().kind()), record.sync_rev()));

    let store = db.workspace();
    let mut tx = db
        .begin_write()
        .await
        .context("starting a workspace page's application")?;
    store.begin_applying(&mut tx).await?;
    for unread in &command.unread {
        store
            .park(
                &unread.record,
                &unread.reason,
                command.now_unix_millis,
                &mut tx,
            )
            .await?;
    }
    let mut result = AppliedWorkspaceRecords::default();
    for record in values.into_iter().chain(tombstones) {
        let id = record.id().clone();
        let outcome = apply_record(
            &store,
            &mut tx,
            record,
            command.caught_up,
            command.now_unix_millis,
        )
        .await?;
        result.record(id, outcome);
    }
    retry_parked(
        &store,
        &mut tx,
        command.caught_up,
        command.now_unix_millis,
        &mut result,
    )
    .await?;
    store.end_applying(&mut tx).await?;
    result.peer_held = store
        .put_peer_cursor(
            &command.peer,
            WorkspaceCursor {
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
        .context("committing a workspace page's application")?;
    Ok(result)
}

impl AppliedWorkspaceRecords {
    fn record(&mut self, id: WorkspaceRecordId, outcome: Outcome) {
        match outcome {
            Outcome::Held => {}
            Outcome::Applied(applied) => self.applied.push((id.kind(), applied)),
            Outcome::Kept => self.kept.push(id),
            Outcome::Parked(refusal) => self.parked.push((id, refusal)),
        }
    }
}

async fn apply_record<D: AppDbTransaction, S: WorkspaceStore<D>>(
    store: &S,
    tx: &mut D,
    record: WorkspaceRecord,
    caught_up: bool,
    now_unix_millis: i64,
) -> anyhow::Result<Outcome> {
    // A reading this far ahead would carry into every version this box stamps after it.
    if record
        .version()
        .hlc
        .leads(now_unix_millis, WORKSPACE_CLOCK_LEAD_MAX)
    {
        return park(
            store,
            tx,
            &record,
            WorkspaceApplyRefusal::ClockAhead,
            now_unix_millis,
        )
        .await;
    }
    store.receive_clock(record.version().hlc, tx).await?;
    let held = store.record_version(record.id(), tx).await?;
    if !record.version().supersedes(held.as_ref()) {
        store.unpark(record.id(), tx).await?;
        return Ok(Outcome::Held);
    }
    tx.savepoint().await?;
    let applied = match store
        .apply(record.id(), record.value(), Some(record.version()), tx)
        .await
    {
        Ok(applied) => applied,
        Err(error) => {
            tx.rollback_to_savepoint().await?;
            return Err(error.context(format!("applying {}", record.id())));
        }
    };
    match applied {
        Ok(applied) => {
            tx.release_savepoint().await?;
            store
                .put_record_version(record.id(), record.version(), record.value().is_none(), tx)
                .await?;
            store.unpark(record.id(), tx).await?;
            Ok(Outcome::Applied(applied))
        }
        Err(WorkspaceApplyRefusal::Referenced) if caught_up && record.value().is_none() => {
            tx.rollback_to_savepoint().await?;
            store.stamp(record.id(), tx).await?;
            store.unpark(record.id(), tx).await?;
            Ok(Outcome::Kept)
        }
        Err(refusal) => {
            tx.rollback_to_savepoint().await?;
            park(store, tx, &record, refusal, now_unix_millis).await
        }
    }
}

async fn park<D: AppDbTransaction, S: WorkspaceStore<D>>(
    store: &S,
    tx: &mut D,
    record: &WorkspaceRecord,
    refusal: WorkspaceApplyRefusal,
    now_unix_millis: i64,
) -> anyhow::Result<Outcome> {
    let encoded = EncodedWorkspaceRecord {
        kind: record.id().kind().as_str().to_owned(),
        key: record.id().key().to_owned(),
        version: record.version().clone(),
        encoded: pb::WorkspaceRecord::from(record).encode_to_vec(),
    };
    store
        .park(&encoded, &refusal.to_string(), now_unix_millis, tx)
        .await?;
    Ok(Outcome::Parked(refusal))
}

/// Tries the parked records again until a pass applies none, since one may wait for another; a
/// record this build cannot read stays parked as it is.
pub(crate) async fn retry_parked<D: AppDbTransaction, S: WorkspaceStore<D>>(
    store: &S,
    tx: &mut D,
    caught_up: bool,
    now_unix_millis: i64,
    result: &mut AppliedWorkspaceRecords,
) -> anyhow::Result<()> {
    let mut waiting: Vec<WorkspaceRecord> = store
        .parked(tx)
        .await?
        .into_iter()
        .filter_map(|encoded| {
            let record = pb::WorkspaceRecord::decode(encoded.as_slice()).ok()?;
            WorkspaceRecord::try_from(record).ok()
        })
        .collect();
    result.parked.clear();
    // Each pass that applies something leaves fewer waiting, so the passes end.
    loop {
        let waiting_count = waiting.len();
        let mut still_waiting = Vec::with_capacity(waiting_count);
        for record in waiting {
            let id = record.id().clone();
            match apply_record(store, tx, record.clone(), caught_up, now_unix_millis).await? {
                Outcome::Parked(refusal) => still_waiting.push((record, refusal)),
                outcome => result.record(id, outcome),
            }
        }
        if still_waiting.is_empty() || still_waiting.len() == waiting_count {
            result.parked = still_waiting
                .into_iter()
                .map(|(record, refusal)| (record.id().clone(), refusal))
                .collect();
            return Ok(());
        }
        waiting = still_waiting
            .into_iter()
            .map(|(record, _)| record)
            .collect();
    }
}
