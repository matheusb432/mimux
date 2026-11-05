use mimux_models::agents::{AgentHostName, AgentSyncCursor};

use crate::{agents::agent_thread_store::AgentThreadReadStore, ports::app_db::AppDb};

#[derive(Debug)]
pub struct GetAgentSyncCursor {
    pub peer: AgentHostName,
}

/// Reads how far this host pulled a peer's rows, which its next pull resumes after.
#[cqrsy::query]
pub async fn execute(
    query: GetAgentSyncCursor,
    db: &impl AppDb,
) -> anyhow::Result<Option<AgentSyncCursor>> {
    db.agent_threads().sync_peer(&query.peer, db).await
}
