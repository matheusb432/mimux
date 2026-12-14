//! Permission hooks name the tool but omit the call ID. Match against the calls that were
//! running when the hook was stamped, including a subagent's and calls that since ended.

use crate::agents::{AgentTime, AgentToolName, AgentToolUseId};

const PERMISSION_CALLS_KEPT_MAX: usize = 32;

#[derive(Clone, Debug)]
struct PermissionCall {
    tool: AgentToolName,
    id: AgentToolUseId,
    started_at: AgentTime,
    finished_at: Option<AgentTime>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct AgentPermissionCalls {
    calls: Vec<PermissionCall>,
    /// A finish whose tool we cannot identify could have closed an unmatched request.
    unidentified_finish: Option<AgentTime>,
    answered_through: Option<AgentTime>,
}

pub(super) enum PermissionMatch {
    Open(Option<AgentToolUseId>),
    Closed,
}

impl AgentPermissionCalls {
    pub(super) fn start(&mut self, tool: &AgentToolName, id: &AgentToolUseId, at: AgentTime) {
        if self.calls.len() == PERMISSION_CALLS_KEPT_MAX {
            let forgotten = self.calls.remove(0);
            self.unidentified_finish = self.unidentified_finish.max(forgotten.finished_at);
        }
        self.calls.push(PermissionCall {
            tool: tool.clone(),
            id: id.clone(),
            started_at: at,
            finished_at: None,
        });
    }

    pub(super) fn finish(&mut self, id: Option<&AgentToolUseId>, at: AgentTime) {
        if let Some(call) = self.calls.iter_mut().find(|call| Some(&call.id) == id) {
            call.finished_at = call.finished_at.max(Some(at));
        } else {
            self.unidentified_finish = self.unidentified_finish.max(Some(at));
        }
    }

    pub(super) fn answer(&mut self, at: AgentTime) {
        self.answered_through = self.answered_through.max(Some(at));
    }

    pub(super) fn permission_for(&self, tool: &AgentToolName, at: AgentTime) -> PermissionMatch {
        if self.answered_through.is_some_and(|answered| at <= answered) {
            return PermissionMatch::Closed;
        }
        let matching = self
            .calls
            .iter()
            .rev()
            .find(|call| call.tool == *tool && call.started_at <= at);
        match matching {
            Some(call) if call.finished_at.is_none() => {
                PermissionMatch::Open(Some(call.id.clone()))
            }
            Some(call) if call.finished_at.is_some_and(|end| at <= end) => PermissionMatch::Closed,
            _ if self.unidentified_finish.is_some_and(|end| at <= end) => PermissionMatch::Closed,
            _ => PermissionMatch::Open(None),
        }
    }
}
