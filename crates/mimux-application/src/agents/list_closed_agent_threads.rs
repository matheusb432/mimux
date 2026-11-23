use mimux_models::agents::{
    AGENT_CLOSED_THREADS_PAGE_MAX, AgentClosedThreadsCursor, AgentClosedThreadsPage,
    AgentThreadPeers, AgentThreadSearch, AgentTime,
};

use crate::{
    agents::agent_thread_store::AgentThreadReadStore,
    ports::app_db::{AppDb, AppDbReadTransaction as _},
};

#[derive(Debug)]
pub struct ListClosedAgentThreads {
    pub peers: AgentThreadPeers,
    /// Lists only the threads it finds, or every closed thread without one. A page continues
    /// the search its cursor came from.
    pub search: Option<AgentThreadSearch>,
    /// Where an earlier page ended, or `None` for the newest.
    pub after: Option<AgentClosedThreadsCursor>,
    /// At most [`AGENT_CLOSED_THREADS_PAGE_MAX`], and at least one.
    pub limit: usize,
    pub now: AgentTime,
}

/// Reads a page of the threads that count as closed, own and replicated, latest closed first.
/// A page continues after the last thread of the one before it, so threads that close meanwhile
/// do not move it.
#[cqrsy::query]
pub async fn execute(
    query: ListClosedAgentThreads,
    db: &impl AppDb,
) -> anyhow::Result<AgentClosedThreadsPage> {
    let limit = query.limit.clamp(1, AGENT_CLOSED_THREADS_PAGE_MAX);
    let mut read = db.begin_read().await?;
    let mut closed = db
        .agent_threads()
        .closed_threads(
            query.now,
            query.search.as_ref(),
            query.after.as_ref(),
            limit + 1,
            &mut read,
        )
        .await?;
    read.end().await?;
    let more = closed.len() > limit;
    closed.truncate(limit);
    let next = more
        .then(|| closed.last())
        .flatten()
        .map(|last| AgentClosedThreadsCursor {
            closed_at: last.closed_at,
            key: last.stored.thread.key.clone(),
        });
    Ok(AgentClosedThreadsPage {
        threads: closed
            .into_iter()
            .map(|closed| {
                query.peers.listing(
                    closed.stored.thread,
                    closed.stored.review.as_ref(),
                    query.now,
                )
            })
            .collect(),
        next,
    })
}
