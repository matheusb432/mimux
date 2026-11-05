//! Streams this machine's rows to a host that replicates its threads: an announcement, the rows
//! after the host's cursor, then each batch of rows as it commits, and this machine's live
//! agents too unless the host asked for rows alone.

use std::collections::VecDeque;

use futures_util::stream;
use mimux_application::agents::agent_thread_store::AgentSyncRevisionRange;
use mimux_models::agents::{
    AgentStatuses, AgentSyncAnnouncement, AgentSyncCursor, AgentSyncRevision, AgentsSnapshot,
};
use mimux_wire::pb;
use tokio::sync::watch;
use tonic::Status;

use super::{super::Updates, AgentsResponses};
use crate::{agents::AgentMonitor, state::AppState};

pub(super) fn watch(
    state: &AppState,
    request: &pb::WatchAgentsRequest,
    sync: pb::AgentSyncRequest,
    announcement: &AgentSyncAnnouncement,
    committed: watch::Receiver<AgentSyncRevision>,
) -> Updates<pb::WatchAgentsResponse> {
    let sent_through =
        AgentSyncCursor::resume_after(sync.cursor.map(AgentSyncCursor::from), announcement);
    let live = (!sync.rows_only).then(|| {
        let mut agents = state.agents.subscribe_local();
        agents.mark_changed();
        (agents, AgentsResponses::new(request))
    });
    let watch = SyncWatch {
        agents: state.agents.clone(),
        committed,
        sent_through,
        pending: VecDeque::from([pb::WatchAgentsResponse::from(announcement)]),
        live,
    };
    Box::pin(stream::unfold(watch, |mut watch| async move {
        let response = watch.next().await?;
        Some((response, watch))
    }))
}

struct SyncWatch {
    agents: AgentMonitor,
    committed: watch::Receiver<AgentSyncRevision>,
    /// The observer holds every row through this revision once it merged what was sent.
    sent_through: AgentSyncRevision,
    /// Responses ready to send, at most one page's.
    pending: VecDeque<pb::WatchAgentsResponse>,
    live: Option<(watch::Receiver<AgentStatuses>, AgentsResponses)>,
}

/// Why a watch stops: its stream ends, or fails with a status.
type Stop = Option<Status>;

impl SyncWatch {
    /// The next response: what is ready, else the rows committed past what was sent, a page at
    /// a time, else the agents once they change.
    async fn next(&mut self) -> Option<Result<pb::WatchAgentsResponse, Status>> {
        loop {
            if let Some(response) = self.pending.pop_front() {
                return Some(Ok(response));
            }
            let through = *self.committed.borrow_and_update();
            let readied = if through > self.sent_through {
                self.read_page(through).await
            } else {
                self.wait_for_change().await
            };
            if let Err(stop) = readied {
                return stop.map(Err);
            }
        }
    }

    /// Readies the responses of a page of the rows after those sent, through `through`.
    async fn read_page(&mut self, through: AgentSyncRevision) -> Result<(), Stop> {
        let range = AgentSyncRevisionRange {
            after: self.sent_through,
            through,
        };
        let rows = self.agents.own_sync_rows(range).await.map_err(|error| {
            tracing::warn!(
                error = format!("{error:#}"),
                "reading agent rows for a replicating host failed"
            );
            Some(Status::unavailable(
                "this machine's agent threads cannot be read",
            ))
        })?;
        self.sent_through = rows.through();
        self.pending
            .extend(mimux_wire::agents::sync_rows_responses(&rows));
        Ok(())
    }

    /// Waits for a commit or, unless the watcher wants rows alone, readies the response to a
    /// change of the agents.
    async fn wait_for_change(&mut self) -> Result<(), Stop> {
        let Self {
            committed,
            live,
            pending,
            ..
        } = self;
        let Some((agents, responses)) = live else {
            return committed.changed().await.map_err(|_| None);
        };
        tokio::select! {
            changed = committed.changed() => changed.map_err(|_| None),
            changed = agents.changed() => {
                changed.map_err(|_| None)?;
                let snapshot = AgentsSnapshot {
                    local: agents.borrow_and_update().clone(),
                    remote_hosts: Vec::new(),
                };
                pending.extend(responses.respond(Some(&snapshot), None));
                Ok(())
            }
        }
    }
}
