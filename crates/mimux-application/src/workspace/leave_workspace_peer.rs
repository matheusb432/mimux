use anyhow::Context as _;
use mimux_models::MachineName;

#[derive(Debug)]
pub struct LeaveWorkspacePeer {
    pub peer: MachineName,
}

/// Stops replicating `peer` on this box only, keeping the workspace as it is; returns whether
/// this box had joined it.
#[cqrsy::command]
pub async fn execute(
    command: LeaveWorkspacePeer,
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<bool> {
    let removed = sqlx::query("DELETE FROM workspace_peer WHERE peer_machine = ?1")
        .bind(command.peer.as_ref())
        .execute(connection)
        .await
        .context("leaving a workspace peer")?
        .rows_affected();
    Ok(removed > 0)
}
