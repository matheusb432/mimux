//! Publishes agents: every agent this machine knows, or only its own for the hosts that observe
//! it, as complete snapshots, as changes after a first snapshot, or as a summary; with the
//! threads this machine lists for clients that ask; and, for a host that replicates this
//! machine's threads, its rows.

use futures_util::stream;
use mimux_models::agents::{
    AgentStatuses, AgentThreadHistory, AgentsSnapshot, AgentsSnapshotChanges, AgentsSummary,
};
use mimux_wire::pb;
use tokio::sync::watch;

use super::Updates;
use crate::{demand::Interest, state::AppState};

mod sync;

pub(super) fn watch(
    state: &AppState,
    request: pb::WatchAgentsRequest,
) -> Updates<pb::WatchAgentsResponse> {
    if request.local_only
        && let Some(sync) = request.sync
        && let Some((announcement, committed)) = state.agents.sync_source()
    {
        return sync::watch(state, &request, sync, &announcement, committed);
    }
    let source = if request.local_only {
        let mut receiver = state.agents.subscribe_local();
        receiver.mark_changed();
        AgentsSource::Local(receiver)
    } else {
        let (mut receiver, interest) = state.agents.subscribe();
        receiver.mark_changed();
        AgentsSource::All(receiver, interest)
    };
    let threads = (request.threads || (request.summary && !request.local_only)).then(|| {
        let mut receiver = state.agents.subscribe_history();
        receiver.mark_changed();
        receiver
    });
    let updates = AgentsUpdates { source, threads };
    let responses = AgentsResponses::new(&request);
    Box::pin(stream::unfold(
        (updates, responses),
        |(mut updates, mut responses)| async move {
            loop {
                let (snapshot, threads) = updates.next().await?;
                if let Some(response) = responses.respond(snapshot.as_ref(), threads.as_ref()) {
                    return Some((Ok(response), (updates, responses)));
                }
            }
        },
    ))
}

enum AgentsSource {
    All(watch::Receiver<AgentsSnapshot>, Interest),
    Local(watch::Receiver<AgentStatuses>),
}

impl AgentsSource {
    fn receiver_snapshot(&mut self) -> AgentsSnapshot {
        match self {
            Self::All(receiver, _interest) => receiver.borrow_and_update().clone(),
            Self::Local(receiver) => AgentsSnapshot {
                local: receiver.borrow_and_update().clone(),
                remote_hosts: Vec::new(),
            },
        }
    }

    async fn next(&mut self) -> Option<AgentsSnapshot> {
        match self {
            Self::All(receiver, _interest) => receiver.changed().await.ok()?,
            Self::Local(receiver) => receiver.changed().await.ok()?,
        }
        Some(self.receiver_snapshot())
    }

    /// The snapshot, if it changed since the last one taken.
    fn changed(&mut self) -> Option<AgentsSnapshot> {
        let changed = match self {
            Self::All(receiver, _interest) => receiver.has_changed(),
            Self::Local(receiver) => receiver.has_changed(),
        };
        changed.unwrap_or(false).then(|| self.receiver_snapshot())
    }
}

/// The agents, and the threads for a watcher that asked for them.
struct AgentsUpdates {
    source: AgentsSource,
    threads: Option<watch::Receiver<AgentThreadHistory>>,
}

impl AgentsUpdates {
    /// The agents and the threads that changed, at least one of them, or `None` once the
    /// server stops publishing.
    async fn next(&mut self) -> Option<(Option<AgentsSnapshot>, Option<AgentThreadHistory>)> {
        let Some(threads) = &mut self.threads else {
            return Some((Some(self.source.next().await?), None));
        };
        tokio::select! {
            biased;
            snapshot = self.source.next() => {
                let history = threads
                    .has_changed()
                    .unwrap_or(false)
                    .then(|| threads.borrow_and_update().clone());
                Some((Some(snapshot?), history))
            }
            changed = threads.changed() => {
                changed.ok()?;
                let history = threads.borrow_and_update().clone();
                Some((self.source.changed(), Some(history)))
            }
        }
    }
}

/// What one watcher still needs to hear of each snapshot.
pub(super) enum AgentsResponses {
    /// The latest snapshot, which each response carries whole.
    Snapshots(Option<AgentsSnapshot>),
    Changes(Option<AgentsSnapshot>),
    Summary {
        latest: Option<AgentsSnapshot>,
        history: Option<AgentThreadHistory>,
        sent: Option<AgentsSummary>,
    },
}

impl AgentsResponses {
    pub(super) const fn new(request: &pb::WatchAgentsRequest) -> Self {
        if request.summary {
            Self::Summary {
                latest: None,
                history: None,
                sent: None,
            }
        } else if request.changes {
            Self::Changes(None)
        } else {
            Self::Snapshots(None)
        }
    }

    /// The response telling this watcher about `snapshot` and `threads`, those that changed, or
    /// `None` when it tells nothing new.
    pub(super) fn respond(
        &mut self,
        snapshot: Option<&AgentsSnapshot>,
        threads: Option<&AgentThreadHistory>,
    ) -> Option<pb::WatchAgentsResponse> {
        let mut response = match self {
            Self::Snapshots(latest) => {
                if let Some(snapshot) = snapshot {
                    *latest = Some(snapshot.clone());
                }
                pb::WatchAgentsResponse::from(latest.as_ref()?)
            }
            Self::Changes(sent) => {
                let response = changes_response(sent.as_ref(), snapshot, threads.is_some())?;
                if let Some(current) = snapshot {
                    *sent = Some(current.clone());
                }
                response
            }
            Self::Summary {
                latest,
                history,
                sent,
            } => {
                if let Some(snapshot) = snapshot {
                    *latest = Some(snapshot.clone());
                }
                if let Some(threads) = threads {
                    *history = Some(threads.clone());
                }
                let summary = AgentsSummary::new(latest.as_ref()?, history.as_ref());
                if sent.as_ref() == Some(&summary) {
                    return None;
                }
                let response = (&summary).into();
                *sent = Some(summary);
                return Some(response);
            }
        };
        response.threads = threads.map(Into::into);
        Some(response)
    }
}

/// The response that changes `sent`, the snapshot a watcher holds, to `current`, if the agents
/// changed: a complete first one, else what changed. With `threads` that changed, a response
/// goes even when no agent did.
fn changes_response(
    sent: Option<&AgentsSnapshot>,
    current: Option<&AgentsSnapshot>,
    threads: bool,
) -> Option<pb::WatchAgentsResponse> {
    match (sent, current) {
        (None, None) => None,
        (None, Some(current)) => Some(current.into()),
        (Some(previous), Some(current)) => {
            let changes = AgentsSnapshotChanges::between(previous, current);
            (!changes.is_empty() || threads).then(|| (&changes).into())
        }
        (Some(_), None) => Some(pb::WatchAgentsResponse {
            changes: true,
            ..pb::WatchAgentsResponse::default()
        }),
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        SessionName,
        agents::{
            AgentActivity, AgentActivityRevision, AgentConversationId, AgentHarness, AgentStatus,
            AgentThreadKey, AgentTime, AgentToolName,
        },
        terminal_activity::TerminalPaneId,
    };
    use mimux_wire::agents::follow_agents;

    use super::*;

    fn snapshot(running_tool: Option<&str>, activity: AgentActivity) -> AgentsSnapshot {
        AgentsSnapshot {
            local: AgentStatuses::try_new(vec![AgentStatus {
                thread: AgentThreadKey {
                    harness: AgentHarness::ClaudeCode,
                    conversation: AgentConversationId::try_new("a".to_owned()).unwrap(),
                },
                session: SessionName::try_new("atlas".to_owned()).unwrap(),
                pane: TerminalPaneId::new(1),
                activity,
                activity_revision: AgentActivityRevision::new(1),
                step: None,
                turn_started_at: Some(AgentTime::from_unix_micros(0)),
                activity_changed_at: AgentTime::from_unix_micros(0),
                context: None,
                tasks: Vec::new(),
                running_tool: running_tool.and_then(AgentToolName::from_text),
                answering: false,
                live_subagents: 0,
                live_subagent_types: Vec::new(),
                prompt_cache: None,
                context_tokens: None,
                title: None,
                claude_home: None,
                silent_since: None,
                typed_answer: None,
                retrying: false,
                turn_questions: None,
            }])
            .unwrap(),
            remote_hosts: Vec::new(),
        }
    }

    fn request(changes: bool, summary: bool) -> pb::WatchAgentsRequest {
        pb::WatchAgentsRequest {
            local_only: false,
            changes,
            summary,
            ..pb::WatchAgentsRequest::default()
        }
    }

    #[test]
    fn changes_follow_a_complete_first_response_and_skip_unchanged_snapshots() {
        let first = snapshot(None, AgentActivity::Working);
        let second = snapshot(Some("Bash"), AgentActivity::Working);
        let mut responses = AgentsResponses::new(&request(true, false));
        let response = responses.respond(Some(&first), None).unwrap();
        assert!(!response.changes);
        let followed = follow_agents(None, response).unwrap();
        assert!(responses.respond(Some(&first), None).is_none());
        let response = responses.respond(Some(&second), None).unwrap();
        assert!(response.changes);
        assert_eq!(follow_agents(Some(&followed), response), Ok(second));
    }

    #[test]
    fn summaries_are_sent_only_when_counts_or_marks_could_change() {
        let mut responses = AgentsResponses::new(&request(true, true));
        let first = responses
            .respond(Some(&snapshot(None, AgentActivity::Working)), None)
            .unwrap();
        assert!(first.summary.is_some() && first.agents.is_empty());
        assert!(
            responses
                .respond(Some(&snapshot(Some("Bash"), AgentActivity::Working)), None)
                .is_none(),
            "a tool starting changes no summary"
        );
        assert!(
            responses
                .respond(Some(&snapshot(None, AgentActivity::Done(None))), None)
                .is_some()
        );
    }

    #[test]
    fn a_summary_follows_close_and_reopen_without_an_agent_update() {
        use mimux_models::agents::{
            AgentHostName, AgentOwnerEpoch, AgentSubagents, AgentTaskIds, AgentThread,
            AgentThreadHost, AgentThreadListing, AgentThreadReviewState, AgentThreadVersion,
        };
        let snapshot = snapshot(None, AgentActivity::Done(None));
        let agent = snapshot.local.as_slice().first().unwrap();
        let owner = AgentHostName::try_new("tower".to_owned()).unwrap();
        let listing = AgentThreadListing {
            thread: AgentThread {
                key: agent.thread.clone(),
                owner: owner.clone(),
                version: AgentThreadVersion {
                    owner_epoch: AgentOwnerEpoch::new(1),
                    activity_revision: agent.activity_revision,
                },
                session: Some(agent.session.clone()),
                pane: agent.pane,
                working_directory: None,
                claude_home: None,
                title: None,
                tasks: AgentTaskIds::default(),
                activity: agent.activity.clone(),
                typed_answer: None,
                turn_started_at: agent.turn_started_at,
                activity_changed_at: agent.activity_changed_at,
                reported_at: agent.activity_changed_at,
                context: None,
                context_tokens: None,
                subagents: AgentSubagents::default(),
                first_seen_at: agent.activity_changed_at,
                ended: None,
            },
            state: AgentThreadReviewState::AwaitingReview,
            stale: false,
        };
        let mut history = AgentThreadHistory {
            unclosed: vec![listing],
            closed: Vec::new(),
            hosts: vec![AgentThreadHost {
                host: owner,
                closed_unlisted: false,
                sync: None,
            }],
        };
        let mut responses = AgentsResponses::new(&request(true, true));
        let first = responses.respond(Some(&snapshot), Some(&history)).unwrap();
        assert_eq!(first.summary.unwrap().counts.unwrap().to_review, 1);

        let mut closed = history.unclosed.pop().unwrap();
        closed.state = AgentThreadReviewState::Closed {
            at: AgentTime::from_unix_micros(1),
        };
        history.closed.push(closed);
        let closed = responses.respond(None, Some(&history)).unwrap();
        assert!(
            closed.threads.is_none(),
            "summaries carry counts without thread rows"
        );
        let summary = closed.summary.unwrap();
        assert_eq!(summary.counts.unwrap().to_review, 0);
        assert_eq!(
            summary.agents[0].state,
            i32::from(pb::AgentSummaryState::Done)
        );
        assert!(responses.respond(None, Some(&history)).is_none());

        let mut reopened = history.closed.pop().unwrap();
        reopened.state = AgentThreadReviewState::AwaitingReview;
        history.unclosed.push(reopened);
        let reopened = responses.respond(None, Some(&history)).unwrap();
        assert_eq!(reopened.summary.unwrap().counts.unwrap().to_review, 1);
    }

    #[test]
    fn clients_that_predate_changes_receive_every_snapshot_whole() {
        let mut responses = AgentsResponses::new(&request(false, false));
        let first = snapshot(None, AgentActivity::Working);
        assert!(responses.respond(Some(&first), None).is_some());
        let repeated = responses.respond(Some(&first), None).unwrap();
        assert_eq!(AgentsSnapshot::try_from(repeated), Ok(first));
    }
}
