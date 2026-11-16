use anyhow::Context as _;
use mimux_models::workspace::{WorkspaceRecordId, WorkspaceRecordKind, WorkspaceSyncRevision};

use super::{
    apply_workspace_records::{AppliedWorkspaceRecords, retry_parked},
    workspace_store::{WorkspaceApplied, WorkspaceApplyRefusal, WorkspaceStore},
};
use crate::ports::app_db::{AppDb, AppDbTransaction};

#[derive(Debug)]
pub struct RetryParkedWorkspaceRecords {
    pub now_unix_millis: i64,
}

#[derive(Debug, Default)]
pub struct RetriedWorkspaceRecords {
    /// Each record that changed here, with what it changed beyond itself.
    pub applied: Vec<(WorkspaceRecordKind, WorkspaceApplied)>,
    /// The records that still wait, with why.
    pub parked: Vec<(WorkspaceRecordId, WorkspaceApplyRefusal)>,
    /// The last place in this box's change sequence after the retry.
    pub sync_rev: WorkspaceSyncRevision,
}

/// Tries the parked records again between a peer's pages, since a change here may have made
/// room for one, or this box's clock caught up with one. A tombstone of a record something here
/// still references waits on for the peer's next page, which tells whether more follow.
#[cqrsy::command]
pub async fn execute(
    command: RetryParkedWorkspaceRecords,
    db: &impl AppDb,
) -> anyhow::Result<RetriedWorkspaceRecords> {
    let store = db.workspace();
    let mut tx = db
        .begin_write()
        .await
        .context("starting to retry parked workspace records")?;
    store.begin_applying(&mut tx).await?;
    let mut retried = AppliedWorkspaceRecords::default();
    retry_parked(
        &store,
        &mut tx,
        false,
        command.now_unix_millis,
        &mut retried,
    )
    .await?;
    store.end_applying(&mut tx).await?;
    let sync_rev = store.sync_rev(&mut tx).await?;
    tx.commit()
        .await
        .context("committing the retried workspace records")?;
    Ok(RetriedWorkspaceRecords {
        applied: retried.applied,
        parked: retried.parked,
        sync_rev,
    })
}
