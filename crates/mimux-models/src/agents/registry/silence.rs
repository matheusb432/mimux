//! Flags an agent whose open turn went without a report or a running call for
//! [`AGENT_SILENCE_AFTER`].

use super::{AgentRecord, AgentRegistry};
use crate::agents::{
    AGENT_SILENCE_AFTER, AgentActivity, AgentEvent, AgentThreadKey, AgentTime, AgentToolUseId,
};

/// Tools whose call runs a subagent, whose own calls and reports show its progress.
const AGENT_DELEGATING_TOOLS: [&str; 2] = ["Agent", "Task"];
/// Bounds the subagents' calls tracked as running; the oldest drops first.
const AGENT_SUBAGENT_CALLS_MAX: usize = 32;

#[derive(Clone, Debug)]
pub(super) struct AgentSilence {
    /// When the agent last reported anything but a status line.
    heard_at: AgentTime,
    /// Subagents' calls that have not finished, oldest first.
    subagent_calls: Vec<AgentToolUseId>,
    silent: bool,
}

impl AgentSilence {
    pub(super) const fn new(heard_at: AgentTime) -> Self {
        Self {
            heard_at,
            subagent_calls: Vec::new(),
            silent: false,
        }
    }

    /// When the agent last reported, while it is silent.
    pub(super) fn since(&self) -> Option<AgentTime> {
        self.silent.then_some(self.heard_at)
    }
}

impl AgentRecord {
    /// Hears a report's event at `at`, on this host's clock, which a status line's does not count
    /// as. Returns whether it ended the agent's silence.
    pub(super) fn hear(&mut self, event: &AgentEvent, at: AgentTime) -> bool {
        let silence = &mut self.silence;
        match event {
            AgentEvent::StatusMeasured(_) => return false,
            AgentEvent::ToolStarted {
                tool_use: Some(tool_use),
                subagent: Some(_),
                ..
            } => {
                if silence.subagent_calls.len() == AGENT_SUBAGENT_CALLS_MAX {
                    silence.subagent_calls.remove(0);
                }
                silence.subagent_calls.push(tool_use.clone());
            }
            AgentEvent::ToolFinished {
                tool_use: Some(tool_use),
                ..
            } => silence.subagent_calls.retain(|running| running != tool_use),
            _ => {}
        }
        silence.heard_at = silence.heard_at.max(at);
        std::mem::take(&mut silence.silent)
    }

    /// Whether the agent's turn is open with nothing running that reports on its own: it works,
    /// or its subagents work for it, and no call runs but one that delegates to a subagent.
    fn can_go_silent(&self) -> bool {
        let subagents_live = self.subagents.count() > 0;
        let open = match self.activity {
            AgentActivity::Working => true,
            AgentActivity::Done(_) => subagents_live,
            AgentActivity::Waiting(_) | AgentActivity::Errored(_) => false,
        };
        let main_calls_quiet = self
            .running_tools
            .iter()
            .all(|(_, tool)| AGENT_DELEGATING_TOOLS.contains(&tool.as_ref()));
        let subagent_calls_quiet = !subagents_live || self.silence.subagent_calls.is_empty();
        self.codex_input.is_none() && open && main_calls_quiet && subagent_calls_quiet
    }

    /// When the agent goes silent unless it reports first.
    pub(super) fn silence_deadline(&self) -> Option<AgentTime> {
        (!self.silence.silent && self.can_go_silent())
            .then(|| self.silence.heard_at.saturating_add(AGENT_SILENCE_AFTER))
    }
}

impl AgentRegistry {
    /// Flags the agents whose silence lasted until `now`, and returns them.
    pub fn mark_silences(&mut self, now: AgentTime) -> Vec<AgentThreadKey> {
        self.agents
            .iter_mut()
            .filter_map(|(thread, record)| {
                if record.subagents.count() == 0 {
                    record.silence.subagent_calls.clear();
                }
                if record
                    .silence_deadline()
                    .is_none_or(|deadline| deadline > now)
                {
                    return None;
                }
                record.silence.silent = true;
                Some(thread.clone())
            })
            .collect()
    }

    /// When the registry next has a continue due or an agent going silent, if ever.
    #[must_use]
    pub fn next_deadline(&self) -> Option<AgentTime> {
        self.agents
            .values()
            .flat_map(|record| [record.continues.due_at, record.silence_deadline()])
            .flatten()
            .min()
    }
}
