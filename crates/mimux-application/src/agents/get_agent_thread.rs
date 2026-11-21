use mimux_models::agents::AgentThreadKey;

use crate::{
    agents::agent_thread_store::{AgentThreadReadStore, StoredAgentThread},
    ports::app_db::{AppDb, AppDbReadTransaction as _},
};

#[derive(Debug)]
pub struct GetAgentThread {
    pub key: AgentThreadKey,
}

/// Reads a thread's stored row and its review, as a host that does not hold the thread live
/// needs them to take it up.
#[cqrsy::query]
pub async fn execute(
    query: GetAgentThread,
    db: &impl AppDb,
) -> anyhow::Result<Option<StoredAgentThread>> {
    let mut read = db.begin_read().await?;
    let thread = db.agent_threads().thread(&query.key, &mut read).await?;
    read.end().await?;
    Ok(thread)
}
