use std::{fmt, num::NonZeroUsize, time::Duration};

use super::{AgentStatuses, AgentTime};

/// How many of a machine's agents are working, when any are.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AgentsWorking(NonZeroUsize);

impl AgentsWorking {
    #[must_use]
    pub const fn new(count: NonZeroUsize) -> Self {
        Self(count)
    }

    #[must_use]
    pub fn from_statuses(agents: &AgentStatuses) -> Option<Self> {
        let working = agents
            .as_slice()
            .iter()
            .filter(|agent| agent.is_working())
            .count();
        NonZeroUsize::new(working).map(Self::new)
    }

    #[must_use]
    pub const fn count(self) -> NonZeroUsize {
        self.0
    }
}

impl fmt::Display for AgentsWorking {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0.get() {
            1 => formatter.write_str("1 agent working"),
            count => write!(formatter, "{count} agents working"),
        }
    }
}

/// Whether a machine's agents work, or else when the last of them was active, so an idle machine
/// can wait until they have rested for a while before it sleeps.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentsActivity {
    Working(AgentsWorking),
    /// No agent works. `last_active_at` is the latest moment an agent's activity changed or, for
    /// a silent one, it last reported; absent when the machine has no agent.
    Resting {
        last_active_at: Option<AgentTime>,
    },
}

impl AgentsActivity {
    #[must_use]
    pub fn from_statuses(agents: &AgentStatuses) -> Self {
        if let Some(working) = AgentsWorking::from_statuses(agents) {
            return Self::Working(working);
        }
        let last_active_at = agents
            .as_slice()
            .iter()
            .map(|agent| {
                agent
                    .silent_since
                    .map_or(agent.activity_changed_at, |since| {
                        since.max(agent.activity_changed_at)
                    })
            })
            .max();
        Self::Resting { last_active_at }
    }

    /// Whether no agent has been active within `rest` before `now`; an activity later than
    /// `now`, as a clock set back leaves, counts as recent.
    #[must_use]
    pub fn rested_for(self, rest: Duration, now: AgentTime) -> bool {
        match self {
            Self::Working(_) => false,
            Self::Resting { last_active_at } => {
                last_active_at.is_none_or(|at| at.saturating_add(rest) <= now)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        SessionName,
        agents::{
            AgentActivity, AgentActivityRevision, AgentConversationId, AgentHarness, AgentPending,
            AgentStatus, AgentThreadKey, AgentTime, AgentTurnEnding,
        },
        terminal_activity::TerminalPaneId,
    };

    fn status(name: &str, activity: AgentActivity) -> AgentStatus {
        AgentStatus {
            thread: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new(name.to_owned()).unwrap(),
            },
            session: SessionName::try_new(name.to_owned()).unwrap(),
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

    fn working(agents: Vec<AgentStatus>) -> Option<String> {
        AgentsWorking::from_statuses(&AgentStatuses::try_new(agents).unwrap())
            .map(|working| working.to_string())
    }

    #[test]
    fn running_turns_and_delegating_agents_count_as_working() {
        let mut delegating = status("delegating", AgentActivity::Done(None));
        delegating.live_subagents = 2;
        assert_eq!(
            working(vec![
                status("turn", AgentActivity::Working),
                delegating,
                status(
                    "answered",
                    AgentActivity::Done(Some(AgentTurnEnding::Answered))
                ),
            ]),
            Some("2 agents working".to_owned())
        );
        assert_eq!(
            working(vec![status("turn", AgentActivity::Working)]),
            Some("1 agent working".to_owned())
        );
    }

    fn at_minute(minute: i64) -> AgentTime {
        AgentTime::from_unix_micros(minute * 60_000_000)
    }

    fn activity(agents: Vec<AgentStatus>) -> AgentsActivity {
        AgentsActivity::from_statuses(&AgentStatuses::try_new(agents).unwrap())
    }

    #[test]
    fn a_working_agent_never_counts_as_rested() {
        let activity = activity(vec![status("turn", AgentActivity::Working)]);
        assert!(!activity.rested_for(Duration::from_mins(60), at_minute(10_000)));
    }

    #[test]
    fn rest_counts_from_the_latest_activity_change_or_silent_report() {
        let mut done = status("done", AgentActivity::Done(None));
        done.activity_changed_at = at_minute(30);
        let mut silent = status("silent", AgentActivity::Working);
        silent.activity_changed_at = at_minute(10);
        silent.silent_since = Some(at_minute(40));
        let activity = activity(vec![done, silent]);

        assert_eq!(
            activity,
            AgentsActivity::Resting {
                last_active_at: Some(at_minute(40))
            }
        );
        assert!(!activity.rested_for(Duration::from_mins(60), at_minute(99)));
        assert!(activity.rested_for(Duration::from_mins(60), at_minute(100)));
        assert!(!activity.rested_for(Duration::from_mins(60), at_minute(20)));
    }

    #[test]
    fn a_machine_without_agents_has_rested() {
        assert!(activity(Vec::new()).rested_for(Duration::from_mins(60), at_minute(0)));
    }

    #[test]
    fn idle_waiting_and_silent_agents_leave_the_machine_free_to_sleep() {
        let mut silent = status("silent", AgentActivity::Working);
        silent.silent_since = Some(AgentTime::from_unix_micros(0));
        let waiting = status(
            "waiting",
            AgentActivity::Waiting(AgentPending::Input(
                crate::agents::AgentText::from_text("Proceed?").unwrap(),
            )),
        );
        assert_eq!(
            working(vec![
                silent,
                waiting,
                status("idle", AgentActivity::Done(None)),
            ]),
            None
        );
        assert_eq!(working(Vec::new()), None);
    }
}
