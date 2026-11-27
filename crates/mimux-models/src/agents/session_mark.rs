//! The one mark a session's tab shows: its most urgent agent, or the plain attention dot for a
//! session without agents.

use super::{AgentStatus, AgentSummaryState, AgentsSnapshot};
use crate::HostSession;

/// Ordered by urgency, so a tab holding several sessions shows the greatest.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum SessionMark {
    /// Something without an agent asked for attention, such as a bell or a finished command.
    Attention,
    /// An agent finished its turn since anyone viewed the session.
    Finished,
    /// An agent's turn failed.
    Failed,
    /// An agent waits on its owner's answer.
    NeedsOwner,
}

impl SessionMark {
    /// The mark of a session running `agents` whose attention is `attention_pending`. A session
    /// with agents shows only what they need: their attention marks them finished, and working
    /// agents show nothing.
    #[must_use]
    pub fn new<'a>(
        agents: impl IntoIterator<Item = &'a AgentStatus>,
        attention_pending: bool,
    ) -> Option<Self> {
        Self::from_states(
            agents.into_iter().map(AgentStatus::summary_state),
            attention_pending,
        )
    }

    /// The mark of a session whose agents are in `states`, as [`Self::new`] decides it from their
    /// summaries.
    #[must_use]
    pub fn from_states(
        states: impl IntoIterator<Item = AgentSummaryState>,
        attention_pending: bool,
    ) -> Option<Self> {
        let mut states = states.into_iter().peekable();
        if states.peek().is_none() {
            return attention_pending.then_some(Self::Attention);
        }
        states
            .filter_map(|state| match state {
                AgentSummaryState::Waiting => Some(Self::NeedsOwner),
                AgentSummaryState::Failed => Some(Self::Failed),
                AgentSummaryState::Done if attention_pending => Some(Self::Finished),
                AgentSummaryState::Working
                | AgentSummaryState::Delegating
                | AgentSummaryState::Done => None,
            })
            .max()
    }
}

impl AgentsSnapshot {
    /// The agents that run in `session`, on this machine or the host it names.
    pub fn session_agents<'a>(
        &'a self,
        session: &'a HostSession,
    ) -> impl Iterator<Item = &'a AgentStatus> {
        self.hosted_agents()
            .filter(move |agent| {
                agent.host == session.host() && agent.status.session == *session.name()
            })
            .map(|agent| agent.status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        RemoteHost, SessionName,
        agents::{
            AgentActivity, AgentActivityRevision, AgentConversationId, AgentFailure, AgentHarness,
            AgentPending, AgentStatuses, AgentText, AgentThreadKey, AgentTime, AgentTurnEnding,
            RemoteHostAgents, RemoteHostAgentsObservation,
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

    fn waiting() -> AgentActivity {
        AgentActivity::Waiting(AgentPending::Input(
            AgentText::from_text("Continue?").unwrap(),
        ))
    }

    fn failed() -> AgentActivity {
        AgentActivity::Errored(AgentFailure {
            kind: AgentText::from_text("overloaded").unwrap(),
            message: None,
        })
    }

    fn answered() -> AgentActivity {
        AgentActivity::Done(Some(AgentTurnEnding::Answered))
    }

    #[test]
    fn a_session_without_agents_shows_its_attention_as_the_plain_dot() {
        assert_eq!(SessionMark::new([], true), Some(SessionMark::Attention));
        assert_eq!(SessionMark::new([], false), None);
    }

    #[test]
    fn agents_replace_the_dot_with_what_they_need() {
        let working = agent("a", "atlas", AgentActivity::Working);
        assert_eq!(SessionMark::new([&working], true), None);
        let done = agent("b", "atlas", answered());
        assert_eq!(SessionMark::new([&done], false), None);
        assert_eq!(SessionMark::new([&done], true), Some(SessionMark::Finished));
        let delegating = AgentStatus {
            live_subagents: 2,
            ..done.clone()
        };
        assert_eq!(SessionMark::new([&delegating], true), None);
    }

    #[test]
    fn the_most_urgent_agent_marks_the_session_whether_or_not_it_was_viewed() {
        let done = agent("a", "atlas", answered());
        let errored = agent("b", "atlas", failed());
        let asking = agent("c", "atlas", waiting());
        assert_eq!(
            SessionMark::new([&done, &errored], false),
            Some(SessionMark::Failed)
        );
        assert_eq!(
            SessionMark::new([&done, &asking, &errored], true),
            Some(SessionMark::NeedsOwner)
        );
    }

    #[test]
    fn another_hosts_agent_raised_attention_when_its_activity_needs_the_owner_or_finished() {
        let working = agent("a", "atlas", AgentActivity::Working);
        let advanced = |activity, live_subagents| AgentStatus {
            activity,
            activity_revision: AgentActivityRevision::new(2),
            live_subagents,
            ..working.clone()
        };
        assert!(advanced(waiting(), 0).raised_attention_since(&working));
        assert!(advanced(answered(), 0).raised_attention_since(&working));
        assert!(!advanced(answered(), 1).raised_attention_since(&working));
        let aborted = AgentActivity::Done(Some(AgentTurnEnding::Aborted));
        assert!(!advanced(aborted, 0).raised_attention_since(&working));
        let finished = advanced(answered(), 0);
        assert!(!finished.raised_attention_since(&finished));
    }

    #[test]
    fn a_session_finds_its_agents_on_its_own_host() {
        let host = RemoteHost::try_new("laptop".to_owned()).unwrap();
        let snapshot = AgentsSnapshot {
            local: AgentStatuses::try_new(vec![agent("a", "atlas", AgentActivity::Working)])
                .unwrap(),
            remote_hosts: vec![RemoteHostAgents {
                connection: crate::RemoteHostConnection::default(),
                host: host.clone(),
                observation: RemoteHostAgentsObservation::Observed(
                    AgentStatuses::try_new(vec![
                        agent("b", "atlas", waiting()),
                        agent("c", "lumen", failed()),
                    ])
                    .unwrap(),
                ),
            }],
        };
        let atlas = SessionName::try_new("atlas".to_owned()).unwrap();
        let remote: Vec<_> = snapshot
            .session_agents(&HostSession::remote(host, atlas.clone()))
            .map(|agent| agent.thread.conversation.as_ref().to_owned())
            .collect();
        assert_eq!(remote, ["b"]);
        let local = HostSession::local(atlas);
        assert_eq!(snapshot.session_agents(&local).count(), 1);
    }
}
