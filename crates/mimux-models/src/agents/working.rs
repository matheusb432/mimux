use std::{fmt, num::NonZeroUsize};

use super::AgentStatuses;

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
