//! Owned thread rows projected from the shared lifecycle zones.

use mimux_models::{
    agents::{
        AgentActivity, AgentActivityRevision, AgentKey, AgentStatus, AgentTask, AgentThread,
        AgentThreadHistory, AgentThreadListing, AgentTime, AgentsSnapshot, HostedAgent,
        thread_zones::{ClosedThread, LocalReviews, ThreadZones, ZonedThread, turn_since},
    },
    details::DetailsUrgency,
};

use super::agent_row::ListedAgent;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ThreadReviewChoice {
    Close { revision: AgentActivityRevision },
    Reopen,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ThreadZone {
    NeedsOwner,
    ToReview,
    Working,
    Closed { at: AgentTime },
}

impl ThreadZone {
    pub(crate) const fn urgency(self) -> Option<DetailsUrgency> {
        match self {
            Self::NeedsOwner => Some(DetailsUrgency::NeedsYou),
            Self::ToReview => Some(DetailsUrgency::ToReview),
            Self::Working => Some(DetailsUrgency::Working),
            Self::Closed { .. } => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ListedThread {
    agent: ListedAgent,
    zone: ThreadZone,
    listing: Option<AgentThreadListing>,
}

impl ListedThread {
    pub(crate) fn key(&self) -> AgentKey {
        self.agent.hosted().key()
    }

    pub(crate) const fn agent(&self) -> &ListedAgent {
        &self.agent
    }

    pub(crate) const fn zone(&self) -> ThreadZone {
        self.zone
    }

    pub(super) fn into_listing(self) -> Option<AgentThreadListing> {
        self.listing
    }

    pub(crate) fn resumable(&self) -> Option<&AgentThread> {
        let thread = &self.listing.as_ref()?.thread;
        (thread.ended.is_some() && thread.working_directory.is_some()).then_some(thread)
    }

    pub(crate) fn since(&self) -> AgentTime {
        match self.zone {
            ThreadZone::Closed { at } => at,
            ThreadZone::Working => turn_since(&self.agent.status),
            ThreadZone::NeedsOwner | ThreadZone::ToReview => self
                .listing
                .as_ref()
                .map_or(self.agent.status.activity_changed_at, |listing| {
                    listing.thread.last_activity_at()
                }),
        }
    }

    /// The row of a closed thread a search found, keyed as `history`'s rows are.
    pub(crate) fn found_closed(
        listing: &AgentThreadListing,
        history: Option<&AgentThreadHistory>,
    ) -> Option<Self> {
        let closed = ClosedThread::found(listing, history)?;
        Self::zoned(&closed.thread, ThreadZone::Closed { at: closed.at })
    }

    fn live(agent: HostedAgent<'_>, zone: ThreadZone) -> Self {
        Self {
            agent: ListedAgent {
                host: agent.host.cloned(),
                status: agent.status.clone(),
            },
            zone,
            listing: None,
        }
    }

    fn zoned(thread: &ZonedThread<'_>, zone: ThreadZone) -> Option<Self> {
        match thread {
            ZonedThread::Live(agent) => Some(Self::live(*agent, zone)),
            ZonedThread::Listed { listing, key } => {
                let thread = &listing.thread;
                let activity = match zone {
                    ThreadZone::Working => AgentActivity::Working,
                    _ if thread.ended.is_some() => AgentActivity::Done(None),
                    _ => thread.activity.clone(),
                };
                Some(Self {
                    agent: ListedAgent {
                        host: key.host.clone(),
                        status: AgentStatus {
                            thread: thread.key.clone(),
                            session: thread.session.clone()?,
                            pane: thread.pane,
                            activity,
                            activity_revision: thread.version.activity_revision,
                            step: None,
                            turn_started_at: thread.turn_started_at,
                            activity_changed_at: thread.last_activity_at(),
                            context: thread.context,
                            tasks: thread
                                .tasks
                                .as_slice()
                                .iter()
                                .map(|id| AgentTask {
                                    id: id.clone(),
                                    summary: None,
                                })
                                .collect(),
                            running_tool: None,
                            answering: false,
                            live_subagents: if thread.ended.is_some() {
                                0
                            } else {
                                u32::try_from(thread.subagents.live().len()).unwrap_or(u32::MAX)
                            },
                            live_subagent_types: thread
                                .subagents
                                .live()
                                .iter()
                                .filter_map(|agent| agent.agent_type.clone())
                                .collect(),
                            prompt_cache: None,
                            context_tokens: thread.context_tokens,
                            title: thread.title.clone(),
                            claude_home: thread.claude_home.clone(),
                            silent_since: None,
                            typed_answer: None,
                            retrying: false,
                            turn_questions: None,
                        },
                    },
                    zone,
                    listing: Some((*listing).clone()),
                })
            }
        }
    }
}

pub(crate) fn list_threads(
    snapshot: &AgentsSnapshot,
    history: Option<&AgentThreadHistory>,
    reviews: &LocalReviews,
) -> Vec<ListedThread> {
    let zones = ThreadZones::new(snapshot, history, reviews);
    zones
        .needs_owner
        .iter()
        .map(|agent| ListedThread::live(*agent, ThreadZone::NeedsOwner))
        .chain(
            zones
                .to_review
                .iter()
                .filter_map(|thread| ListedThread::zoned(thread, ThreadZone::ToReview)),
        )
        .chain(
            zones
                .working
                .iter()
                .filter_map(|thread| ListedThread::zoned(thread, ThreadZone::Working)),
        )
        .chain(zones.closed.iter().filter_map(|closed| {
            ListedThread::zoned(&closed.thread, ThreadZone::Closed { at: closed.at })
        }))
        .collect()
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        SessionName,
        agents::{
            AgentHostName, AgentOwnerEpoch, AgentSubagents, AgentTaskIds, AgentThreadEnd,
            AgentThreadEndReason, AgentThreadHost, AgentThreadReviewState, AgentThreadVersion,
            AgentWorkingDirectory,
        },
    };

    use super::*;
    use crate::views::agents::agent_row::test_agent;

    #[test]
    fn ended_history_keeps_its_host_and_session_and_only_resumes_with_a_directory() {
        let status = test_agent("harbor-2", AgentActivity::Working);
        let thread = AgentThread {
            key: status.thread.clone(),
            owner: AgentHostName::try_new("rig".to_owned()).unwrap(),
            version: AgentThreadVersion {
                owner_epoch: AgentOwnerEpoch::new(1),
                activity_revision: status.activity_revision,
            },
            session: Some(status.session),
            pane: status.pane,
            working_directory: AgentWorkingDirectory::try_new("/work/harbor".to_owned()).ok(),
            claude_home: None,
            title: None,
            tasks: AgentTaskIds::default(),
            activity: status.activity,
            typed_answer: None,
            turn_started_at: None,
            activity_changed_at: status.activity_changed_at,
            reported_at: status.activity_changed_at,
            context: None,
            context_tokens: None,
            subagents: AgentSubagents::default(),
            first_seen_at: status.activity_changed_at,
            ended: Some(AgentThreadEnd {
                at: AgentTime::from_unix_micros(10),
                reason: AgentThreadEndReason::PaneClosed,
            }),
        };
        let mut history = AgentThreadHistory {
            unclosed: vec![AgentThreadListing {
                thread,
                state: AgentThreadReviewState::AwaitingReview,
                stale: true,
            }],
            closed: Vec::new(),
            hosts: vec![AgentThreadHost {
                host: AgentHostName::try_new("local".to_owned()).unwrap(),
                closed_unlisted: false,
                sync: None,
            }],
        };
        let snapshot = AgentsSnapshot::default();
        let reviews = LocalReviews::default();
        let rows = list_threads(&snapshot, Some(&history), &reviews);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].zone(), ThreadZone::ToReview);
        assert_eq!(rows[0].key().host.as_ref().map(AsRef::as_ref), Some("rig"));
        assert_eq!(
            rows[0].agent().status.session,
            SessionName::try_new("harbor-2".to_owned()).unwrap()
        );
        assert_eq!(rows[0].agent().status.activity, AgentActivity::Done(None));
        assert_eq!(rows[0].since(), AgentTime::from_unix_micros(10));
        assert!(rows[0].resumable().is_some());

        history.unclosed[0].thread.working_directory = None;
        assert!(
            list_threads(&snapshot, Some(&history), &reviews)[0]
                .resumable()
                .is_none()
        );
        history.unclosed[0].thread.working_directory =
            AgentWorkingDirectory::try_new("/work/harbor".to_owned()).ok();
        history.unclosed[0].thread.ended = None;
        history.unclosed[0].state = AgentThreadReviewState::Open;
        let rows = list_threads(&snapshot, Some(&history), &reviews);
        assert_eq!(rows[0].zone(), ThreadZone::Working);
        assert!(rows[0].resumable().is_none());
    }
}
