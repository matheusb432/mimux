use anyhow::Context as _;
use mimux_models::{MachineName, workspace::WorkspaceCursor};
use sqlx::Row as _;

use super::store;

#[derive(Debug)]
pub struct GetWorkspacePeers;

/// A peer this box joined, and how far it pulled the peer's records.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspacePeer {
    pub machine: MachineName,
    /// `None` until the first page from the peer applied.
    pub cursor: Option<WorkspaceCursor>,
    pub joined_at_unix_millis: i64,
    pub synced_at_unix_millis: Option<i64>,
}

/// The peers this box joined, by machine name.
#[cqrsy::query]
pub async fn execute(
    _query: GetWorkspacePeers,
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<Vec<WorkspacePeer>> {
    sqlx::query(
        "SELECT peer_machine, incarnation, sync_rev, joined_at, synced_at FROM workspace_peer \
         ORDER BY peer_machine",
    )
    .fetch_all(connection)
    .await
    .context("reading the workspace peers")?
    .into_iter()
    .map(|row| {
        let incarnation: Option<i64> = row.try_get("incarnation")?;
        Ok(WorkspacePeer {
            machine: MachineName::try_new(row.try_get("peer_machine")?)
                .context("decoding a workspace peer's name")?,
            cursor: incarnation
                .map(|incarnation| {
                    anyhow::Ok(WorkspaceCursor {
                        incarnation: store::decode_incarnation(incarnation),
                        sync_rev: store::decode_sync_rev(row.try_get("sync_rev")?)?,
                    })
                })
                .transpose()?,
            joined_at_unix_millis: row.try_get("joined_at")?,
            synced_at_unix_millis: row.try_get("synced_at")?,
        })
    })
    .collect()
}
