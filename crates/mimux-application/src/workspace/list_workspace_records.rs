use anyhow::Context as _;
use mimux_models::{
    MachineName,
    workspace::{
        WorkspaceHlc, WorkspaceRecord, WorkspaceRecordPage, WorkspaceSyncRevision, WorkspaceVersion,
    },
};
use sqlx::{Connection as _, Row as _};

use super::{records, store};

/// Bounds the records one page reads.
pub const WORKSPACE_RECORDS_READ_MAX: usize = 256;

#[derive(Debug)]
pub struct ListWorkspaceRecords {
    /// The revision the reader holds records through.
    pub after: WorkspaceSyncRevision,
    /// The last revision the store had committed when the reader asked, which bounds the page so
    /// that a write committing meanwhile waits for the next one.
    pub through: WorkspaceSyncRevision,
}

/// Reads the records that changed after `after`, in change order, with their values as they
/// stand now, in one read so the values agree with the versions beside them.
#[cqrsy::query]
pub async fn execute(
    query: ListWorkspaceRecords,
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<WorkspaceRecordPage> {
    let mut transaction = connection
        .begin()
        .await
        .context("starting the workspace records read")?;
    let limit = i64::try_from(WORKSPACE_RECORDS_READ_MAX).unwrap_or(i64::MAX);
    let rows = sqlx::query(
        "SELECT kind, key, version_hlc, version_machine, sync_rev, deleted FROM workspace_record \
         WHERE sync_rev > ?1 AND sync_rev <= ?2 ORDER BY sync_rev LIMIT ?3",
    )
    .bind(store::encode_sync_rev(query.after)?)
    .bind(store::encode_sync_rev(query.through)?)
    .bind(limit)
    .fetch_all(&mut *transaction)
    .await
    .context("reading changed workspace records")?;
    let full = rows.len() == WORKSPACE_RECORDS_READ_MAX;
    let mut page = Vec::with_capacity(rows.len());
    for row in rows {
        let id = store::decode_record_id(row.try_get("kind")?, row.try_get("key")?)?;
        let version = WorkspaceVersion {
            hlc: WorkspaceHlc::new(row.try_get("version_hlc")?),
            machine: MachineName::try_new(row.try_get("version_machine")?)
                .context("decoding a record's version machine")?,
        };
        let sync_rev = store::decode_sync_rev(row.try_get("sync_rev")?)?;
        // A record whose aggregate is gone reads as its tombstone.
        let value = if row.try_get::<bool, _>("deleted")? {
            None
        } else {
            records::read_value(&mut transaction, &id).await?
        };
        page.push(
            WorkspaceRecord::try_new(id, version, sync_rev, value)
                .context("assembling a workspace record")?,
        );
    }
    transaction
        .rollback()
        .await
        .context("ending the workspace records read")?;
    let through = if full {
        page.last().map_or(query.through, WorkspaceRecord::sync_rev)
    } else {
        query.through
    };
    WorkspaceRecordPage::try_new(page, through).context("ordering a workspace records page")
}
