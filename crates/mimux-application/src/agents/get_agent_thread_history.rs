use mimux_models::agents::{
    AGENT_THREADS_CLOSED_SHOWN, AGENT_THREADS_UNCLOSED_SHOWN_MAX, AgentClosedThreadsCursor,
    AgentThreadHistory, AgentThreadPeers, AgentTime,
};

use crate::{
    agents::agent_thread_store::AgentThreadReadStore,
    ports::app_db::{AppDb, AppDbReadTransaction as _},
};

#[derive(Debug)]
pub struct GetAgentThreadHistory {
    /// This machine and how it replicates each peer, which marks the threads of peers it is not
    /// connected to as stale.
    pub peers: AgentThreadPeers,
    pub now: AgentTime,
}

#[derive(Debug)]
pub struct AgentThreadHistoryRead {
    pub history: AgentThreadHistory,
    /// When a thread next counts as closed while nothing new happens to it, which changes the
    /// history by itself.
    pub next_change_at: Option<AgentTime>,
}

/// Reads the threads the agents stream lists, own and replicated: those not closed yet, the
/// newest closed ones, and the hosts they belong to, each with whether it holds closed threads
/// older than those, which costs one lookup per host only when any exist. One read sees them
/// all, so a thread a concurrent write closes or reopens shows in exactly one list.
#[cqrsy::query]
pub async fn execute(
    query: GetAgentThreadHistory,
    db: &impl AppDb,
) -> anyhow::Result<AgentThreadHistoryRead> {
    let store = db.agent_threads();
    let now = query.now;
    let mut read = db.begin_read().await?;
    let unclosed = store
        .unclosed_threads(now, AGENT_THREADS_UNCLOSED_SHOWN_MAX, &mut read)
        .await?;
    let mut closed = store
        .closed_threads(now, None, None, AGENT_THREADS_CLOSED_SHOWN + 1, &mut read)
        .await?;
    let unlisted = closed.split_off(closed.len().min(AGENT_THREADS_CLOSED_SHOWN));
    let next_change_at = store.next_settles_at(now, &mut read).await?;
    let peers = &query.peers;
    let owners = unclosed
        .iter()
        .map(|stored| &stored.thread)
        .chain(
            closed
                .iter()
                .chain(&unlisted)
                .map(|closed| &closed.stored.thread),
        )
        .map(|thread| &thread.owner);
    let mut hosts = AgentThreadHistory::hosts(peers, owners);
    if let (Some(last), false) = (closed.last(), unlisted.is_empty()) {
        let after = AgentClosedThreadsCursor {
            closed_at: last.closed_at,
            key: last.stored.thread.key.clone(),
        };
        for host in &mut hosts {
            host.closed_unlisted = store
                .holds_closed_after(&host.host, &after, &mut read)
                .await?;
        }
    }
    read.end().await?;
    Ok(AgentThreadHistoryRead {
        history: AgentThreadHistory {
            unclosed: unclosed
                .into_iter()
                .map(|stored| peers.listing(stored.thread, stored.review.as_ref(), now))
                .collect(),
            closed: closed
                .into_iter()
                .map(|closed| {
                    peers.listing(closed.stored.thread, closed.stored.review.as_ref(), now)
                })
                .collect(),
            hosts,
        },
        next_change_at,
    })
}
