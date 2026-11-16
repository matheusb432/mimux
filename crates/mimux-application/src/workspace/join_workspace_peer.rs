use anyhow::Context as _;
use mimux_models::MachineName;

use super::workspace_store::WorkspaceStore;
use crate::ports::app_db::{AppDb, AppDbTransaction};

#[derive(Debug)]
pub struct JoinWorkspacePeer {
    pub peer: MachineName,
    pub now_unix_millis: i64,
}

/// Starts replicating `peer`, which this box's observers pull from the start.
#[cqrsy::command]
pub async fn execute(command: JoinWorkspacePeer, db: &impl AppDb) -> anyhow::Result<()> {
    let mut tx = db
        .begin_write()
        .await
        .context("starting a workspace join")?;
    db.workspace()
        .join_peer(&command.peer, command.now_unix_millis, &mut tx)
        .await?;
    tx.commit().await.context("committing a workspace join")
}
