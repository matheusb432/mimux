use anyhow::Context as _;
use mimux_models::workspace::{WorkspaceRecordId, WorkspaceRecordValue};
use sqlx::{Connection as _, Row as _, SqliteConnection};

use super::{records, store};

/// The live records that carry a shared ID, which a join or an import matches by name.
const SHARED_RECORDS: &str = "\
    SELECT 'core.terminal_action' AS kind, shared_id AS key FROM terminal_action \
        WHERE shared_id IS NOT NULL \
    UNION ALL SELECT 'core.terminal_keybar', shared_id FROM terminal_keybar WHERE shared_id IS NOT NULL \
    UNION ALL SELECT 'core.cmd_palette_menu', shared_id FROM cmd_palette_menu \
        WHERE shared_id IS NOT NULL \
    UNION ALL SELECT 'core.terminal_controls', shared_id FROM terminal_controls \
        WHERE shared_id IS NOT NULL \
    UNION ALL SELECT 'core.terminal_layout', shared_id FROM terminal_layout WHERE shared_id IS NOT NULL \
    UNION ALL SELECT 'core.profile', shared_id FROM profile WHERE shared_id IS NOT NULL";

#[derive(Debug)]
pub struct ListSharedWorkspaceRecords;

/// Every layout, keybar, menu, controls set, custom action, and profile with its value, read from
/// the tables alone, so that it reads a database whose store holds no versions, such as one an
/// import stages.
#[cqrsy::query]
pub async fn execute(
    _query: ListSharedWorkspaceRecords,
    connection: &mut SqliteConnection,
) -> anyhow::Result<Vec<(WorkspaceRecordId, WorkspaceRecordValue)>> {
    let mut transaction = connection
        .begin()
        .await
        .context("starting the shared records read")?;
    let records = read(&mut transaction).await?;
    transaction
        .commit()
        .await
        .context("ending the shared records read")?;
    Ok(records)
}

pub(crate) async fn read(
    connection: &mut SqliteConnection,
) -> anyhow::Result<Vec<(WorkspaceRecordId, WorkspaceRecordValue)>> {
    let rows = sqlx::query(SHARED_RECORDS)
        .fetch_all(&mut *connection)
        .await
        .context("listing the records that carry a shared ID")?;
    let mut shared = Vec::with_capacity(rows.len());
    for row in rows {
        let id = store::decode_record_id(row.try_get("kind")?, row.try_get("key")?)?;
        if let Some(value) = records::read_value(connection, &id).await? {
            shared.push((id, value));
        }
    }
    Ok(shared)
}
