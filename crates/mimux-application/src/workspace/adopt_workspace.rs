use anyhow::Context as _;
use mimux_models::{
    MachineName,
    workspace::{
        WorkspaceRecord, WorkspaceRecordId, WorkspaceRecordKind, WorkspaceSyncRevision,
        copy_only_records, match_identities,
    },
};

use super::workspace_store::{WorkspaceApplied, WorkspaceApplyRefusal, WorkspaceStore};
use crate::ports::app_db::{AppDb, AppDbTransaction};

#[derive(Debug)]
pub struct AdoptWorkspace {
    /// The box whose workspace this box takes.
    pub peer: MachineName,
    /// Every record the peer holds.
    pub peer_records: Vec<WorkspaceRecord>,
    /// Every record this box holds.
    pub held_records: Vec<WorkspaceRecord>,
    /// Takes the workspace only to find what this box refuses, then undoes it.
    pub rehearse: bool,
    pub now_unix_millis: i64,
}

#[derive(Debug, Default)]
pub struct AdoptedWorkspace {
    pub applied: Vec<(WorkspaceRecordKind, WorkspaceApplied)>,
    /// How many of this box's own records it deleted, as the peer lacks them.
    pub deleted: usize,
    pub refused: Vec<(WorkspaceRecordId, WorkspaceApplyRefusal)>,
    pub sync_rev: WorkspaceSyncRevision,
    /// Whether this box took the workspace and joined the peer, which it does only when it
    /// refused no record and this was no rehearsal.
    pub committed: bool,
}

/// One write of the adoption.
enum Adoption {
    /// A peer's record, which replaces this box's at the peer's version.
    Take(WorkspaceRecord),
    /// One of this box's records the peer lacks, which this box deletes as a local delete.
    Delete(WorkspaceRecordId),
}

impl Adoption {
    fn id(&self) -> &WorkspaceRecordId {
        match self {
            Self::Take(record) => record.id(),
            Self::Delete(id) => id,
        }
    }
}

/// Makes this box a copy of the peer's workspace: this box's records that name the same thing as
/// one of the peer's take its identity, so their rows keep their IDs here; every record of the
/// peer's replaces this box's at the peer's version, whatever this box held; and this box deletes
/// the records the peer lacks but its paired devices, which both boxes keep. Writes that wait on
/// one another, such as a project whose directory a deleted one held, run again until a pass
/// makes no progress. It all happens in one transaction, which this box undoes when it refuses any
/// write or only rehearses, reporting the refusals; otherwise it joins the peer.
#[cqrsy::command]
pub async fn execute(command: AdoptWorkspace, db: &impl AppDb) -> anyhow::Result<AdoptedWorkspace> {
    let identities = match_identities(&command.peer_records, &command.held_records);
    let mut deletions: Vec<WorkspaceRecordId> =
        copy_only_records(&command.peer_records, &command.held_records, &identities)
            .into_iter()
            .cloned()
            .collect();
    // Dependents go before what they reference.
    deletions.sort_by_key(|id| std::cmp::Reverse(id.kind()));
    let mut takes: Vec<_> = command
        .peer_records
        .into_iter()
        .filter(|record| record.value().is_some())
        .collect();
    takes.sort_by_key(|record| (record.id().kind(), record.sync_rev()));
    let store = db.workspace();
    let mut tx = db
        .begin_write()
        .await
        .context("starting the workspace adoption")?;
    store.begin_applying(&mut tx).await?;
    for ((kind, held), taken) in &identities {
        store.rename_shared_id(*kind, held, taken, &mut tx).await?;
    }
    store.clear_project_tabs(&mut tx).await?;
    let mut result = AdoptedWorkspace::default();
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
            match write(&store, &mut tx, &adoption).await? {
                Ok(applied) => {
                    result.deleted += usize::from(matches!(adoption, Adoption::Delete(_)));
                    result.applied.push((adoption.id().kind(), applied));
                }
                Err(refusal) => refused.push((adoption, refusal)),
            }
        }
        if refused.is_empty() || refused.len() == pending_count {
            result.refused = refused
                .into_iter()
                .map(|(adoption, refusal)| (adoption.id().clone(), refusal))
                .collect();
            break;
        }
        pending = refused.into_iter().map(|(adoption, _)| adoption).collect();
    }
    if command.rehearse || !result.refused.is_empty() {
        tx.rollback()
            .await
            .context("undoing the workspace adoption")?;
        return Ok(result);
    }
    store.end_applying(&mut tx).await?;
    store
        .join_peer(&command.peer, command.now_unix_millis, &mut tx)
        .await?;
    result.sync_rev = store.sync_rev(&mut tx).await?;
    tx.commit()
        .await
        .context("committing the workspace adoption")?;
    result.committed = true;
    Ok(result)
}

/// Makes one write within its own savepoint, which a refusal undoes.
async fn write<D: AppDbTransaction, S: WorkspaceStore<D>>(
    store: &S,
    tx: &mut D,
    adoption: &Adoption,
) -> anyhow::Result<Result<WorkspaceApplied, WorkspaceApplyRefusal>> {
    let (value, version) = match adoption {
        Adoption::Take(record) => {
            store.receive_clock(record.version().hlc, tx).await?;
            (record.value(), Some(record.version()))
        }
        Adoption::Delete(_) => (None, None),
    };
    tx.savepoint().await?;
    let applied = match store.apply(adoption.id(), value, version, tx).await {
        Ok(applied) => applied,
        Err(error) => {
            tx.rollback_to_savepoint().await?;
            return Err(error.context(format!("adopting {}", adoption.id())));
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
                .put_record_version(record.id(), record.version(), false, tx)
                .await?;
        }
        Adoption::Delete(id) => store.stamp_deleted(id, tx).await?,
    }
    Ok(applied)
}
