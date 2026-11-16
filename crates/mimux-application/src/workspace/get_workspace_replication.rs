use anyhow::Context as _;

use super::store::{self, WorkspaceStoreIdentity};

#[derive(Debug)]
pub struct GetWorkspaceReplication;

/// What this box holds of its replication: its store, the records waiting to apply, and how
/// many tombstones it keeps.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceReplicationReport {
    pub store: WorkspaceStoreIdentity,
    /// Each parked record's kind, key, and why it waits.
    pub parked: Vec<(String, String, String)>,
    pub tombstones: u64,
}

#[cqrsy::query]
pub async fn execute(
    _query: GetWorkspaceReplication,
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<WorkspaceReplicationReport> {
    let store = store::identity(&mut *connection)
        .await?
        .context("the workspace store has not been opened")?;
    let parked = sqlx::query_as::<_, (String, String, String)>(
        "SELECT kind, key, reason FROM workspace_parked ORDER BY parked_at, kind, key",
    )
    .fetch_all(&mut *connection)
    .await
    .context("reading parked workspace records")?;
    let tombstones: i64 =
        sqlx::query_scalar("SELECT count(*) FROM workspace_record WHERE deleted = 1")
            .fetch_one(connection)
            .await
            .context("counting workspace tombstones")?;
    Ok(WorkspaceReplicationReport {
        store,
        parked,
        tombstones: u64::try_from(tombstones).unwrap_or_default(),
    })
}
