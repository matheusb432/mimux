//! What a client outside its Agents screen shows of the agents: counts and session marks, without
//! each agent's details.

use super::{
    AgentActivity, AgentStatus, AgentThreadHistory, AgentsSnapshot, RemoteHostAgentsObservation,
    thread_zones::{AgentThreadCounts, LocalReviews, ThreadZones},
};
use crate::{HostSession, RemoteHost, SessionName};

/// Bounds a summary's agents: every agent of this machine and of each host it observes.
pub const AGENTS_SUMMARY_AGENTS_MAX: usize = 1024;

/// What an agent shows in counts and marks.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AgentSummaryState {
    Working,
    /// Done, with subagents still working for it, which clients show as working.
    Delegating,
    Done,
    Waiting,
    Failed,
}

impl AgentSummaryState {
    #[must_use]
    pub const fn needs_owner(self) -> bool {
        matches!(self, Self::Waiting | Self::Failed)
    }

    #[must_use]
    pub const fn is_working(self) -> bool {
        matches!(self, Self::Working | Self::Delegating)
    }
}

impl AgentStatus {
    #[must_use]
    pub const fn summary_state(&self) -> AgentSummaryState {
        match self.activity {
            AgentActivity::Working => AgentSummaryState::Working,
            AgentActivity::Done(_) if self.is_delegating() => AgentSummaryState::Delegating,
            AgentActivity::Done(_) => AgentSummaryState::Done,
            AgentActivity::Waiting(_) => AgentSummaryState::Waiting,
            AgentActivity::Errored(_) => AgentSummaryState::Failed,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentSummary {
    /// The configured host that runs it, or none for this machine.
    pub host: Option<RemoteHost>,
    pub session: SessionName,
    pub state: AgentSummaryState,
}

/// Every known agent's summary, and the hosts whose agents are unknown with why.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentsSummary {
    agents: Vec<AgentSummary>,
    unreachable_hosts: Vec<(RemoteHost, String)>,
    counts: AgentThreadCounts,
}

#[derive(Clone, Copy, Debug, thiserror::Error, Eq, PartialEq)]
#[error("an agents summary holds at most {AGENTS_SUMMARY_AGENTS_MAX} agents")]
pub struct AgentsSummaryError;

impl AgentsSummary {
    pub fn try_new(
        agents: Vec<AgentSummary>,
        unreachable_hosts: Vec<(RemoteHost, String)>,
        counts: Option<AgentThreadCounts>,
    ) -> Result<Self, AgentsSummaryError> {
        if agents.len() > AGENTS_SUMMARY_AGENTS_MAX {
            return Err(AgentsSummaryError);
        }
        let counts = counts.unwrap_or_else(|| AgentThreadCounts {
            needs_owner: agents
                .iter()
                .filter(|agent| agent.state.needs_owner())
                .count(),
            to_review: agents
                .iter()
                .filter(|agent| agent.state == AgentSummaryState::Done)
                .count(),
            working: agents
                .iter()
                .filter(|agent| agent.state.is_working())
                .count(),
        });
        Ok(Self {
            agents,
            unreachable_hosts,
            counts,
        })
    }

    #[must_use]
    pub fn new(snapshot: &AgentsSnapshot, history: Option<&AgentThreadHistory>) -> Self {
        Self {
            counts: ThreadZones::new(snapshot, history, &LocalReviews::default()).counts(),
            agents: snapshot
                .hosted_agents()
                .map(|agent| AgentSummary {
                    host: agent.host.cloned(),
                    session: agent.status.session.clone(),
                    state: agent.status.summary_state(),
                })
                .collect(),
            unreachable_hosts: snapshot
                .remote_hosts
                .iter()
                .filter_map(|remote| match &remote.observation {
                    RemoteHostAgentsObservation::Unreachable(reason) => {
                        Some((remote.host.clone(), reason.clone()))
                    }
                    RemoteHostAgentsObservation::Pending
                    | RemoteHostAgentsObservation::Observed(_) => None,
                })
                .collect(),
        }
    }

    #[must_use]
    pub fn agents(&self) -> &[AgentSummary] {
        &self.agents
    }

    #[must_use]
    pub const fn counts(&self) -> AgentThreadCounts {
        self.counts
    }

    #[must_use]
    pub fn unreachable_hosts(&self) -> &[(RemoteHost, String)] {
        &self.unreachable_hosts
    }

    /// Why `host`'s agents are unknown, while they are.
    #[must_use]
    pub fn unreachable_reason(&self, host: &RemoteHost) -> Option<&str> {
        self.unreachable_hosts
            .iter()
            .find(|(unreachable, _)| unreachable == host)
            .map(|(_, reason)| reason.as_str())
    }

    /// The states of the agents that run in `session`, on this machine or the host it names.
    pub fn session_states<'a>(
        &'a self,
        session: &'a HostSession,
    ) -> impl Iterator<Item = AgentSummaryState> + 'a {
        self.agents
            .iter()
            .filter(move |agent| {
                agent.host.as_ref() == session.host() && agent.session == *session.name()
            })
            .map(|agent| agent.state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        RemoteHostConnection,
        agents::{
            AgentActivityRevision, AgentConversationId, AgentFailure, AgentHarness, AgentPending,
            AgentStatuses, AgentText, AgentThreadKey, AgentTime, AgentTurnEnding, RemoteHostAgents,
        },
        terminal_activity::TerminalPaneId,
    };

    fn agent(conversation: &str, session: &str, activity: AgentActivity) -> AgentStatus {
        AgentStatus {
            thread: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new(conversation.to_owned()).unwrap(),
            },
            session: SessionName::try_new(session.to_owned()).unwrap(),
            pane: TerminalPaneId::new(1),
            activity,
            activity_revision: AgentActivityRevision::new(1),
            step: None,
            turn_started_at: None,
            activity_changed_at: AgentTime::from_unix_micros(0),
            context: None,
            tasks: Vec::new(),
            running_tool: None,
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
        }
    }

    #[test]
    fn a_summary_keeps_each_agents_session_and_state_and_unknown_hosts() {
        let host = RemoteHost::try_new("laptop".to_owned()).unwrap();
        let offline = RemoteHost::try_new("rig".to_owned()).unwrap();
        let delegating = AgentStatus {
            live_subagents: 1,
            ..agent(
                "b",
                "atlas",
                AgentActivity::Done(Some(AgentTurnEnding::Answered)),
            )
        };
        let snapshot = AgentsSnapshot {
            local: AgentStatuses::try_new(vec![
                agent("a", "atlas", AgentActivity::Working),
                delegating,
            ])
            .unwrap(),
            remote_hosts: vec![
                RemoteHostAgents {
                    host: host.clone(),
                    observation: RemoteHostAgentsObservation::Observed(
                        AgentStatuses::try_new(vec![
                            agent(
                                "c",
                                "atlas",
                                AgentActivity::Waiting(AgentPending::Input(
                                    AgentText::from_text("Continue?").unwrap(),
                                )),
                            ),
                            agent(
                                "d",
                                "lumen",
                                AgentActivity::Errored(AgentFailure {
                                    kind: AgentText::from_text("overloaded").unwrap(),
                                    message: None,
                                }),
                            ),
                        ])
                        .unwrap(),
                    ),
                    connection: RemoteHostConnection::default(),
                },
                RemoteHostAgents {
                    host: offline.clone(),
                    observation: RemoteHostAgentsObservation::Unreachable("refused".to_owned()),
                    connection: RemoteHostConnection::default(),
                },
            ],
        };
        let summary = AgentsSummary::new(&snapshot, None);
        let atlas = SessionName::try_new("atlas".to_owned()).unwrap();
        let local: Vec<_> = summary
            .session_states(&HostSession::local(atlas.clone()))
            .collect();
        assert_eq!(
            local,
            [AgentSummaryState::Working, AgentSummaryState::Delegating]
        );
        let remote: Vec<_> = summary
            .session_states(&HostSession::remote(host.clone(), atlas))
            .collect();
        assert_eq!(remote, [AgentSummaryState::Waiting]);
        assert_eq!(summary.unreachable_reason(&offline), Some("refused"));
        assert_eq!(summary.unreachable_reason(&host), None);
        assert_eq!(
            summary
                .agents()
                .iter()
                .filter(|agent| agent.state.needs_owner())
                .count(),
            2
        );
    }

    /// A history whose owner closed `closed_key`'s thread, and where another awaits review.
    fn history_closing(closed_key: &AgentThreadKey) -> AgentThreadHistory {
        use crate::agents::{
            AgentThreadEnd, AgentThreadEndReason, AgentThreadHost, AgentThreadListing,
            AgentThreadReviewState,
            thread::tests::{host, thread, version},
        };

        let mut closed = thread("tower", version(1, 1), 0);
        closed.key = closed_key.clone();
        let mut ended = thread("gus", version(1, 1), 1);
        ended.ended = Some(AgentThreadEnd {
            at: AgentTime::from_unix_micros(2),
            reason: AgentThreadEndReason::ProcessGone,
        });
        AgentThreadHistory {
            unclosed: vec![AgentThreadListing {
                thread: ended,
                state: AgentThreadReviewState::AwaitingReview,
                stale: true,
            }],
            closed: vec![AgentThreadListing {
                thread: closed,
                state: AgentThreadReviewState::Closed {
                    at: AgentTime::from_unix_micros(3),
                },
                stale: false,
            }],
            hosts: vec![AgentThreadHost {
                host: host("tower"),
                closed_unlisted: false,
                sync: None,
            }],
        }
    }

    #[test]
    fn thread_counts_include_history_and_leave_closed_agents_session_marks_intact() {
        let live = agent("closed", "harbor", AgentActivity::Done(None));
        let history = history_closing(&live.thread);
        let mut snapshot = AgentsSnapshot {
            local: AgentStatuses::try_new(vec![live.clone()]).unwrap(),
            remote_hosts: Vec::new(),
        };
        let summary = AgentsSummary::new(&snapshot, Some(&history));
        assert_eq!(
            summary.counts(),
            AgentThreadCounts {
                to_review: 1,
                ..AgentThreadCounts::default()
            }
        );
        assert_eq!(
            summary
                .session_states(&HostSession::local(live.session.clone()))
                .collect::<Vec<_>>(),
            [AgentSummaryState::Done]
        );

        snapshot.local = AgentStatuses::try_new(vec![AgentStatus {
            activity: AgentActivity::Working,
            activity_revision: AgentActivityRevision::new(2),
            ..live
        }])
        .unwrap();
        assert_eq!(
            AgentsSummary::new(&snapshot, Some(&history)).counts(),
            AgentThreadCounts {
                working: 1,
                to_review: 1,
                needs_owner: 0,
            }
        );
    }

    #[test]
    fn the_phone_card_counts_threads_to_review_as_the_summary_does_and_leaves_closed_ones_out() {
        use crate::phone_card::PhoneCardCounts;

        let failed = agent(
            "closed",
            "harbor",
            AgentActivity::Errored(AgentFailure {
                kind: AgentText::from_text("billing_error").unwrap(),
                message: None,
            }),
        );
        let history = history_closing(&failed.thread);
        let answered = AgentStatus {
            turn_started_at: Some(AgentTime::from_unix_micros(1)),
            ..agent(
                "answered",
                "harbor",
                AgentActivity::Done(Some(AgentTurnEnding::Answered)),
            )
        };
        let snapshot = AgentsSnapshot {
            local: AgentStatuses::try_new(vec![failed, answered]).unwrap(),
            remote_hosts: Vec::new(),
        };
        let shown = AgentsSummary::new(&snapshot, Some(&history))
            .counts()
            .to_review;
        assert_eq!(shown, 2);
        assert_eq!(
            PhoneCardCounts::new(&snapshot, Some(&history)),
            PhoneCardCounts {
                to_review: 2,
                waiting: 0,
                failed: 0,
            }
        );
    }

    #[test]
    fn summaries_are_bounded() {
        let agent = AgentSummary {
            host: None,
            session: SessionName::try_new("atlas".to_owned()).unwrap(),
            state: AgentSummaryState::Working,
        };
        assert_eq!(
            AgentsSummary::try_new(vec![agent; AGENTS_SUMMARY_AGENTS_MAX + 1], Vec::new(), None),
            Err(AgentsSummaryError)
        );
    }
}
