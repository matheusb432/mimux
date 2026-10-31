//! Folds agent reports into each agent's activity.

use std::collections::{BTreeSet, HashMap, VecDeque};

use super::{
    AGENT_SUBAGENTS_MAX, AGENTS_MAX, AgentActivity, AgentActivityRevision, AgentConversationId,
    AgentEvent, AgentHarness, AgentPending, AgentReport, AgentStatus, AgentStatusLine,
    AgentStatuses, AgentStep, AgentSubagentId, AgentSubagentIds, AgentTask, AgentTaskId,
    AgentTaskIds, AgentTaskSummary, AgentTime, AgentToolName, AgentToolUseId, AgentTurnEnding,
    ClaudeHome,
};
use crate::{
    SessionName,
    terminal_activity::{TerminalForeground, TerminalPaneId},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentReportOutcome {
    /// Older than the agent's newest report, from an unknown agent the event cannot register, or
    /// beyond the machine's agent bound.
    Ignored,
    Unchanged,
    Changed,
    /// The agent started waiting on its owner, its turn failed, or it finished a turn with no
    /// subagent left working for it.
    RaisesAttention,
}

impl AgentReportOutcome {
    #[must_use]
    pub const fn changed(self) -> bool {
        matches!(self, Self::Changed | Self::RaisesAttention)
    }
}

/// One pane of the default tmux server, as an inspection found it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentPaneObservation {
    pub pane: TerminalPaneId,
    pub session: SessionName,
    pub foreground: TerminalForeground,
}

/// Bounds the main thread's calls tracked as running; parallel calls rarely exceed a few.
const AGENT_RUNNING_TOOLS_MAX: usize = 16;

/// The subagents an agent runs. Their hooks arrive out of order with the main thread's, so they
/// keep their own order: a stop is final, and a start older than the last turn's list is covered
/// by it.
#[derive(Clone, Debug, Default)]
struct AgentSubagents {
    live: Vec<AgentSubagentId>,
    stopped: VecDeque<AgentSubagentId>,
    listed_at: Option<AgentTime>,
}

impl AgentSubagents {
    fn start(&mut self, id: AgentSubagentId, at: AgentTime) -> bool {
        let covered = self.listed_at.is_some_and(|listed| at < listed);
        if covered
            || self.stopped.contains(&id)
            || self.live.contains(&id)
            || self.live.len() == AGENT_SUBAGENTS_MAX
        {
            return false;
        }
        self.live.push(id);
        true
    }

    fn stop(&mut self, id: AgentSubagentId) -> bool {
        let was_live = self.live.len();
        self.live.retain(|live| *live != id);
        if !self.stopped.contains(&id) {
            if self.stopped.len() == AGENT_SUBAGENTS_MAX {
                self.stopped.pop_front();
            }
            self.stopped.push_back(id);
        }
        self.live.len() != was_live
    }

    fn list(&mut self, ids: &AgentSubagentIds, at: AgentTime) -> bool {
        if self.listed_at.is_some_and(|listed| at < listed) {
            return false;
        }
        self.listed_at = Some(at);
        let live: Vec<_> = ids
            .as_slice()
            .iter()
            .filter(|id| !self.stopped.contains(id))
            .cloned()
            .collect();
        let changed = live != self.live;
        self.live = live;
        changed
    }

    fn count(&self) -> u32 {
        // The bound keeps the count far below `u32::MAX`.
        u32::try_from(self.live.len()).unwrap_or(u32::MAX)
    }
}

#[derive(Clone, Debug)]
pub(super) struct AgentRecord {
    pub(super) pane: TerminalPaneId,
    session: Option<SessionName>,
    /// Whether a command has run in the pane; a later shell means the agent exited.
    foreground_command_observed: bool,
    pub(super) activity: AgentActivity,
    revision: AgentActivityRevision,
    /// The call a pending request waits on, whose end answers it.
    awaited_tool_use: Option<AgentToolUseId>,
    /// What a done or failed agent returns to once a background subagent's request is answered.
    idle_before_wait: Option<AgentActivity>,
    /// The latest started call, which a permission request for the same tool waits on.
    started_tool_use: Option<(AgentToolName, AgentToolUseId)>,
    step: Option<AgentStep>,
    /// The main thread's calls that have not finished, oldest first.
    running_tools: Vec<(AgentToolUseId, AgentToolName)>,
    answering: bool,
    subagents: AgentSubagents,
    turn_started_at: Option<AgentTime>,
    activity_changed_at: AgentTime,
    reported_at: AgentTime,
    status_line: AgentStatusLine,
    status_measured_at: Option<AgentTime>,
    tasks: AgentTaskIds,
    harness: AgentHarness,
    claude_home: Option<ClaudeHome>,
}

impl AgentRecord {
    fn new(pane: TerminalPaneId, at: AgentTime) -> Self {
        Self {
            pane,
            session: None,
            foreground_command_observed: false,
            activity: AgentActivity::Done(None),
            revision: AgentActivityRevision::default(),
            awaited_tool_use: None,
            idle_before_wait: None,
            started_tool_use: None,
            step: None,
            running_tools: Vec::new(),
            answering: false,
            subagents: AgentSubagents::default(),
            turn_started_at: None,
            activity_changed_at: at,
            reported_at: at,
            status_line: AgentStatusLine::default(),
            status_measured_at: None,
            tasks: AgentTaskIds::default(),
            harness: AgentHarness::default(),
            claude_home: None,
        }
    }

    pub(super) const fn revision(&self) -> AgentActivityRevision {
        self.revision
    }

    pub(super) const fn harness(&self) -> AgentHarness {
        self.harness
    }

    /// Returns whether the activity changed, and whether the change needs the owner.
    pub(super) fn set_activity(&mut self, activity: AgentActivity, at: AgentTime) -> (bool, bool) {
        if self.activity == activity {
            return (false, false);
        }
        let needs_owner = activity.needs_owner();
        if !matches!(activity, AgentActivity::Waiting(_)) {
            self.awaited_tool_use = None;
            self.idle_before_wait = None;
        }
        self.activity = activity;
        self.revision = self.revision.next();
        self.activity_changed_at = at;
        (true, needs_owner)
    }

    pub(super) fn end_turn(&mut self, activity: AgentActivity, at: AgentTime) -> (bool, bool) {
        self.started_tool_use = None;
        let step_changed = self.step.take().is_some();
        let calls_changed = self.stop_calls();
        let (changed, needs_owner) = self.set_activity(activity, at);
        (changed || step_changed || calls_changed, needs_owner)
    }

    /// Forgets running calls and answering, which a turn's end or a new prompt leaves behind.
    fn stop_calls(&mut self) -> bool {
        let changed = !self.running_tools.is_empty() || self.answering;
        self.running_tools.clear();
        self.answering = false;
        changed
    }

    const fn is_idle(&self) -> bool {
        matches!(
            self.activity,
            AgentActivity::Done(_) | AgentActivity::Errored(_)
        )
    }

    fn wait(
        &mut self,
        pending: AgentPending,
        awaited: Option<AgentToolUseId>,
        at: AgentTime,
    ) -> (bool, bool) {
        // Only a turn that ended resumes: an agent just registered as done is mid-turn.
        let ended = matches!(
            self.activity,
            AgentActivity::Done(Some(_)) | AgentActivity::Errored(_)
        );
        let idle = ended.then(|| self.activity.clone());
        let result = self.set_activity(AgentActivity::Waiting(pending), at);
        if result.0 {
            self.awaited_tool_use = awaited;
            if idle.is_some() {
                self.idle_before_wait = idle;
            }
        }
        result
    }

    /// The activity an answered request leaves: working, or the done or failed state a
    /// background subagent's request interrupted.
    pub(super) fn resumed_activity(&mut self) -> AgentActivity {
        self.idle_before_wait
            .take()
            .unwrap_or(AgentActivity::Working)
    }

    /// Whether the agent waits on a request a background subagent made after its turn ended.
    pub(super) const fn waits_after_turn(&self) -> bool {
        self.idle_before_wait.is_some()
    }

    /// Forgets a finished main-thread call. Returns whether it was running.
    fn retire_call(&mut self, tool_use: &AgentToolUseId) -> bool {
        let calls_before = self.running_tools.len();
        self.running_tools
            .retain(|(running, _)| running != tool_use);
        self.running_tools.len() != calls_before
    }

    fn start_call(
        &mut self,
        step: AgentStep,
        tool_use: Option<AgentToolUseId>,
        by_subagent: bool,
        at: AgentTime,
    ) -> (bool, bool) {
        if let Some(tool_use) = &tool_use {
            self.started_tool_use = Some((step.tool.clone(), tool_use.clone()));
        }
        if by_subagent && self.is_idle() {
            return (false, false);
        }
        let step_changed = self.step.as_ref() != Some(&step);
        let calls_changed = !by_subagent && self.run_call(tool_use, &step.tool);
        self.step = Some(step);
        if self.turn_started_at.is_none() {
            self.turn_started_at = Some(at);
        }
        if by_subagent || matches!(self.activity, AgentActivity::Waiting(_)) {
            return (step_changed || calls_changed, false);
        }
        let (changed, needs_owner) = self.set_activity(AgentActivity::Working, at);
        (changed || step_changed || calls_changed, needs_owner)
    }

    /// Records a main-thread call as running, which ends any answer Claude was writing.
    fn run_call(&mut self, tool_use: Option<AgentToolUseId>, tool: &AgentToolName) -> bool {
        let answer_ended = std::mem::take(&mut self.answering);
        let Some(tool_use) = tool_use else {
            return answer_ended;
        };
        if self.running_tools.len() == AGENT_RUNNING_TOOLS_MAX {
            self.running_tools.remove(0);
        }
        self.running_tools.push((tool_use, tool.clone()));
        true
    }

    fn finish_call(
        &mut self,
        tool_use: Option<&AgentToolUseId>,
        interrupted: bool,
        by_subagent: bool,
        at: AgentTime,
    ) -> (bool, bool) {
        if matches!(
            self.activity,
            AgentActivity::Done(Some(_)) | AgentActivity::Errored(_)
        ) {
            return (false, false);
        }
        if interrupted && !by_subagent {
            return self.end_turn(AgentActivity::Done(Some(AgentTurnEnding::Aborted)), at);
        }
        if self
            .started_tool_use
            .as_ref()
            .is_some_and(|(_, started)| tool_use == Some(started))
        {
            self.started_tool_use = None;
        }
        let calls_changed = tool_use.is_some_and(|tool_use| self.retire_call(tool_use));
        let answers_pending = self
            .awaited_tool_use
            .as_ref()
            .is_none_or(|awaited| tool_use == Some(awaited));
        let waiting = matches!(self.activity, AgentActivity::Waiting(_));
        if (by_subagent && self.is_idle()) || (waiting && !answers_pending) {
            return (calls_changed, false);
        }
        let resumed = if waiting {
            self.resumed_activity()
        } else {
            AgentActivity::Working
        };
        let (changed, needs_owner) = self.set_activity(resumed, at);
        (changed || calls_changed, needs_owner)
    }

    /// Returns whether the event changed the agent, and whether it raises attention on its
    /// session.
    fn apply(&mut self, event: AgentEvent, at: AgentTime) -> (bool, bool) {
        match event {
            // The registry applies these without the record's report order.
            AgentEvent::SessionStarted
            | AgentEvent::SessionEnded
            | AgentEvent::SubagentStarted(_)
            | AgentEvent::SubagentStopped(_)
            | AgentEvent::StatusMeasured(_) => (false, false),
            AgentEvent::PromptSubmitted => {
                let restarted = self.turn_started_at != Some(at) || self.step.is_some();
                self.turn_started_at = Some(at);
                self.step = None;
                // A call denied in the terminal never reports its end.
                self.started_tool_use = None;
                let calls_changed = self.stop_calls();
                let (changed, needs_owner) = self.set_activity(AgentActivity::Working, at);
                (changed || restarted || calls_changed, needs_owner)
            }
            AgentEvent::ToolStarted {
                step,
                tool_use,
                by_subagent,
            } => self.start_call(step, tool_use, by_subagent, at),
            AgentEvent::PermissionRequested(step) => {
                let awaited = self
                    .started_tool_use
                    .as_ref()
                    .filter(|(tool, _)| *tool == step.tool)
                    .map(|(_, tool_use)| tool_use.clone());
                self.wait(AgentPending::Permission(step), awaited, at)
            }
            AgentEvent::QuestionsAsked {
                questions,
                tool_use,
            } => self.wait(AgentPending::Questions(questions), tool_use, at),
            AgentEvent::ToolFinished {
                tool_use,
                interrupted,
                by_subagent,
            } => self.finish_call(tool_use.as_ref(), interrupted, by_subagent, at),
            AgentEvent::AnswerStarted | AgentEvent::AnswerFinished => {
                let answering = matches!(event, AgentEvent::AnswerStarted)
                    && matches!(self.activity, AgentActivity::Working);
                let changed = self.answering != answering;
                self.answering = answering;
                (changed, false)
            }
            AgentEvent::Idle => {
                if self.is_idle() {
                    return (false, false);
                }
                self.end_turn(AgentActivity::Done(Some(AgentTurnEnding::Aborted)), at)
            }
            AgentEvent::InputRequested(message) => {
                if matches!(self.activity, AgentActivity::Waiting(_)) {
                    return (false, false);
                }
                self.wait(AgentPending::Input(message), None, at)
            }
            AgentEvent::TurnStopped {
                background_subagents,
            } => {
                let subagents_changed =
                    background_subagents.is_some_and(|listed| self.subagents.list(&listed, at));
                let revision = self.revision;
                let (changed, _) =
                    self.end_turn(AgentActivity::Done(Some(AgentTurnEnding::Answered)), at);
                let finished = self.revision != revision && self.subagents.count() == 0;
                (changed || subagents_changed, finished)
            }
            AgentEvent::TurnFailed(failure) => self.end_turn(AgentActivity::Errored(failure), at),
        }
    }
}

/// This machine's agents, folded from their reports and named after their panes' sessions.
#[derive(Clone, Debug, Default)]
pub struct AgentRegistry {
    pub(super) agents: HashMap<AgentConversationId, AgentRecord>,
    task_summaries: HashMap<AgentTaskId, AgentTaskSummary>,
}

impl AgentRegistry {
    pub fn apply(&mut self, report: AgentReport) -> AgentReportOutcome {
        let AgentReport {
            conversation,
            pane,
            observed_at,
            tasks,
            harness,
            claude_home,
            event,
        } = report;
        match event {
            AgentEvent::StatusMeasured(status_line) => {
                return self.measure_status(&conversation, observed_at, status_line);
            }
            AgentEvent::SubagentStarted(id) => {
                return self
                    .follow_subagent(&conversation, |subagents| subagents.start(id, observed_at));
            }
            AgentEvent::SubagentStopped(id) => {
                return self.follow_subagent(&conversation, |subagents| subagents.stop(id));
            }
            _ => {}
        }
        let known = self.agents.get(&conversation);
        if known.is_some_and(|record| observed_at < record.reported_at) {
            // A call's late end still retires it: parallel calls finish in any order.
            if let AgentEvent::ToolFinished {
                tool_use: Some(tool_use),
                ..
            } = &event
                && let Some(record) = self.agents.get_mut(&conversation)
                && record.retire_call(tool_use)
            {
                return AgentReportOutcome::Changed;
            }
            return AgentReportOutcome::Ignored;
        }
        if matches!(event, AgentEvent::SessionEnded) {
            return if self.agents.remove(&conversation).is_some() {
                AgentReportOutcome::Changed
            } else {
                AgentReportOutcome::Ignored
            };
        }
        if known.is_none() && !event.registers() {
            return AgentReportOutcome::Ignored;
        }
        let pane_changed = known.is_none_or(|record| record.pane != pane);
        if pane_changed && !self.claim_pane(&conversation, pane, observed_at) {
            return AgentReportOutcome::Ignored;
        }
        let record = self
            .agents
            .entry(conversation)
            .or_insert_with(|| AgentRecord::new(pane, observed_at));
        record.reported_at = observed_at;
        if record.pane != pane {
            record.pane = pane;
            record.session = None;
            record.foreground_command_observed = false;
        }
        let environment_changed =
            record.tasks != tasks || record.harness != harness || record.claude_home != claude_home;
        record.tasks = tasks;
        record.harness = harness;
        record.claude_home = claude_home;
        let (changed, raises_attention) = record.apply(event, observed_at);
        if raises_attention {
            AgentReportOutcome::RaisesAttention
        } else if changed || environment_changed || pane_changed {
            AgentReportOutcome::Changed
        } else {
            AgentReportOutcome::Unchanged
        }
    }

    /// Records what a known agent's status line measured. The status line runs beside the
    /// hooks, so its measurements keep their own order and never make an activity report look
    /// stale. A run that has not measured the context yet keeps the last measurement.
    fn measure_status(
        &mut self,
        conversation: &AgentConversationId,
        at: AgentTime,
        status_line: AgentStatusLine,
    ) -> AgentReportOutcome {
        let Some(record) = self.agents.get_mut(conversation) else {
            return AgentReportOutcome::Ignored;
        };
        if record
            .status_measured_at
            .is_some_and(|measured| at < measured)
        {
            return AgentReportOutcome::Ignored;
        }
        record.status_measured_at = Some(at);
        let measured = AgentStatusLine {
            context: status_line.context.or(record.status_line.context),
            context_tokens: status_line
                .context_tokens
                .or(record.status_line.context_tokens),
            ..status_line
        };
        if record.status_line == measured {
            return AgentReportOutcome::Unchanged;
        }
        record.status_line = measured;
        AgentReportOutcome::Changed
    }

    /// Applies a known agent's subagent start or stop in its own order.
    fn follow_subagent(
        &mut self,
        conversation: &AgentConversationId,
        follow: impl FnOnce(&mut AgentSubagents) -> bool,
    ) -> AgentReportOutcome {
        let Some(record) = self.agents.get_mut(conversation) else {
            return AgentReportOutcome::Ignored;
        };
        if follow(&mut record.subagents) {
            AgentReportOutcome::Changed
        } else {
            AgentReportOutcome::Unchanged
        }
    }

    /// Gives `pane` to `conversation`, forgetting the agent that ran there before, unless that
    /// agent reported later or the machine's agent bound leaves no room.
    fn claim_pane(
        &mut self,
        conversation: &AgentConversationId,
        pane: TerminalPaneId,
        at: AgentTime,
    ) -> bool {
        let previous = self
            .agents
            .iter()
            .find(|(other, record)| *other != conversation && record.pane == pane);
        if let Some((previous, record)) = previous {
            if record.reported_at > at {
                return false;
            }
            let previous = previous.clone();
            self.agents.remove(&previous);
        }
        self.agents.contains_key(conversation) || self.agents.len() < AGENTS_MAX
    }

    /// Names each agent's session after its pane and forgets agents whose pane closed or
    /// returned to a shell. Returns whether any agent changed.
    pub fn observe_panes(&mut self, panes: &[AgentPaneObservation]) -> bool {
        let mut changed = false;
        self.agents.retain(|_, record| {
            let Some(observation) = panes.iter().find(|pane| pane.pane == record.pane) else {
                changed = true;
                return false;
            };
            if observation.foreground != TerminalForeground::Shell {
                record.foreground_command_observed = true;
            }
            if observation.foreground == TerminalForeground::Shell
                && record.foreground_command_observed
            {
                changed = true;
                return false;
            }
            if record.session.as_ref() != Some(&observation.session) {
                record.session = Some(observation.session.clone());
                changed = true;
            }
            true
        });
        changed
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.agents.is_empty()
    }

    /// Whether some agent's pane awaits an inspection to name its session.
    #[must_use]
    pub fn has_unresolved_panes(&self) -> bool {
        self.agents.values().any(|record| record.session.is_none())
    }

    #[must_use]
    pub fn contains(&self, conversation: &AgentConversationId) -> bool {
        self.agents.contains_key(conversation)
    }

    /// The session of an agent whose pane an inspection has found.
    #[must_use]
    pub fn session_of(&self, conversation: &AgentConversationId) -> Option<&SessionName> {
        self.agents.get(conversation)?.session.as_ref()
    }

    /// Every task some agent links.
    #[must_use]
    pub fn task_ids(&self) -> BTreeSet<AgentTaskId> {
        self.agents
            .values()
            .flat_map(|record| record.tasks.as_slice().iter().cloned())
            .collect()
    }

    /// Records what a linked task resolved to, and forgets tasks no agent links. Returns whether
    /// any agent's tasks changed.
    pub fn set_task_summary(&mut self, id: AgentTaskId, summary: Option<AgentTaskSummary>) -> bool {
        let linked = self.task_ids();
        self.task_summaries.retain(|id, _| linked.contains(id));
        if !linked.contains(&id) {
            return false;
        }
        match summary {
            Some(summary) => self.task_summaries.insert(id, summary.clone()) != Some(summary),
            None => self.task_summaries.remove(&id).is_some(),
        }
    }

    /// The agents whose sessions are known.
    #[must_use]
    pub fn statuses(&self) -> AgentStatuses {
        let agents = self
            .agents
            .iter()
            .filter_map(|(conversation, record)| {
                Some(AgentStatus {
                    conversation: conversation.clone(),
                    session: record.session.clone()?,
                    pane: record.pane,
                    activity: record.activity.clone(),
                    activity_revision: record.revision,
                    step: record.step.clone(),
                    turn_started_at: record.turn_started_at,
                    activity_changed_at: record.activity_changed_at,
                    context: record.status_line.context,
                    tasks: record
                        .tasks
                        .as_slice()
                        .iter()
                        .map(|id| AgentTask {
                            id: id.clone(),
                            summary: self.task_summaries.get(id).cloned(),
                        })
                        .collect(),
                    running_tool: record.running_tools.last().map(|(_, tool)| tool.clone()),
                    answering: record.answering,
                    live_subagents: record.subagents.count(),
                    prompt_cache: record.status_line.prompt_cache,
                    context_tokens: record.status_line.context_tokens,
                    title: record.status_line.session_name.clone(),
                    harness: record.harness,
                    claude_home: record.claude_home.clone(),
                })
            })
            .collect();
        AgentStatuses::sorted(agents)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::{
        AgentAnswer, AgentCacheTtl, AgentContextTokens, AgentContextUse, AgentFailure,
        AgentPromptCache, AgentQuestion, AgentQuestions, AgentText,
    };

    fn conversation(raw: &str) -> AgentConversationId {
        AgentConversationId::try_new(raw.to_owned()).unwrap()
    }

    fn text(raw: &str) -> AgentText {
        AgentText::from_text(raw).unwrap()
    }

    fn step(tool: &str, summary: &str) -> AgentStep {
        AgentStep {
            tool: AgentToolName::from_text(tool).unwrap(),
            summary: AgentText::from_text(summary),
        }
    }

    fn tool_use(raw: &str) -> Option<AgentToolUseId> {
        AgentToolUseId::try_new(raw.to_owned()).ok()
    }

    fn report_in(raw: &str, pane: u32, at: i64, event: AgentEvent) -> AgentReport {
        AgentReport {
            conversation: conversation(raw),
            pane: TerminalPaneId::new(pane),
            observed_at: AgentTime::from_unix_micros(at),
            tasks: AgentTaskIds::default(),
            harness: AgentHarness::ClaudeCode,
            claude_home: None,
            event,
        }
    }

    fn stopped() -> AgentEvent {
        AgentEvent::TurnStopped {
            background_subagents: None,
        }
    }

    fn measured(context: AgentContextUse) -> AgentEvent {
        AgentEvent::StatusMeasured(AgentStatusLine {
            context: Some(context),
            ..AgentStatusLine::default()
        })
    }

    fn report(at: i64, event: AgentEvent) -> AgentReport {
        report_in("main", 1, at, event)
    }

    fn observe(registry: &mut AgentRegistry, panes: &[(u32, &str, &str)]) -> bool {
        let panes: Vec<_> = panes
            .iter()
            .map(|(pane, session, process)| AgentPaneObservation {
                pane: TerminalPaneId::new(*pane),
                session: SessionName::try_new((*session).to_owned()).unwrap(),
                foreground: TerminalForeground::from_process_name(process),
            })
            .collect();
        registry.observe_panes(&panes)
    }

    fn activity(registry: &AgentRegistry) -> AgentActivity {
        registry.agents[&conversation("main")].activity.clone()
    }

    fn questions() -> AgentQuestions {
        AgentQuestions::try_new(vec![
            AgentQuestion::try_new(None, text("Which?"), false, vec![text("Red"), text("Blue")])
                .unwrap(),
        ])
        .unwrap()
    }

    #[test]
    fn a_turn_works_waits_on_permission_and_finishes() {
        let mut registry = AgentRegistry::default();
        assert_eq!(
            registry.apply(report(1, AgentEvent::SessionStarted)),
            AgentReportOutcome::Changed
        );
        assert_eq!(activity(&registry), AgentActivity::Done(None));
        assert_eq!(
            registry.apply(report(2, AgentEvent::PromptSubmitted)),
            AgentReportOutcome::Changed
        );
        let write = step("Write", "hello.txt");
        registry.apply(report(
            3,
            AgentEvent::ToolStarted {
                step: write.clone(),
                tool_use: tool_use("call-1"),
                by_subagent: false,
            },
        ));
        assert_eq!(
            registry.apply(report(4, AgentEvent::PermissionRequested(write.clone()))),
            AgentReportOutcome::RaisesAttention
        );
        assert_eq!(
            registry.apply(report(
                5,
                AgentEvent::InputRequested(text("needs permission"))
            )),
            AgentReportOutcome::Unchanged
        );
        assert_eq!(
            activity(&registry),
            AgentActivity::Waiting(AgentPending::Permission(write))
        );
        registry.apply(report(
            6,
            AgentEvent::ToolFinished {
                tool_use: tool_use("call-1"),
                interrupted: false,
                by_subagent: false,
            },
        ));
        assert_eq!(activity(&registry), AgentActivity::Working);
        assert_eq!(
            registry.apply(report(7, stopped())),
            AgentReportOutcome::RaisesAttention
        );
        assert_eq!(
            activity(&registry),
            AgentActivity::Done(Some(AgentTurnEnding::Answered))
        );
        let agent = &registry.agents[&conversation("main")];
        assert_eq!(agent.turn_started_at, Some(AgentTime::from_unix_micros(2)));
        assert_eq!(agent.step, None);
        assert_eq!(agent.revision.get(), 4);
    }

    #[test]
    fn another_calls_end_leaves_a_pending_request_waiting() {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        registry.apply(report(
            2,
            AgentEvent::QuestionsAsked {
                questions: questions(),
                tool_use: tool_use("question"),
            },
        ));
        let finished = |at, id| {
            report(
                at,
                AgentEvent::ToolFinished {
                    tool_use: tool_use(id),
                    interrupted: false,
                    by_subagent: false,
                },
            )
        };
        assert_eq!(
            registry.apply(finished(3, "subagent-call")),
            AgentReportOutcome::Unchanged
        );
        assert!(matches!(activity(&registry), AgentActivity::Waiting(_)));
        registry.apply(finished(4, "question"));
        assert_eq!(activity(&registry), AgentActivity::Working);
    }

    #[test]
    fn a_permission_never_waits_on_a_finished_call() {
        let mut registry = AgentRegistry::default();
        let started = |at, id| {
            report(
                at,
                AgentEvent::ToolStarted {
                    step: step("Bash", id),
                    tool_use: tool_use(id),
                    by_subagent: false,
                },
            )
        };
        let finished = |at, id| {
            report(
                at,
                AgentEvent::ToolFinished {
                    tool_use: tool_use(id),
                    interrupted: false,
                    by_subagent: false,
                },
            )
        };
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        registry.apply(started(2, "first"));
        registry.apply(finished(3, "first"));
        // The second call's start arrives after its permission request and is too old to apply.
        registry.apply(report(
            5,
            AgentEvent::PermissionRequested(step("Bash", "b")),
        ));
        assert_eq!(
            registry.apply(started(4, "second")),
            AgentReportOutcome::Ignored
        );
        registry.apply(finished(6, "second"));
        assert_eq!(activity(&registry), AgentActivity::Working);

        // A call denied in the terminal reports no end before the next prompt.
        registry.apply(started(7, "denied"));
        registry.apply(report(
            8,
            AgentEvent::PermissionRequested(step("Bash", "d")),
        ));
        registry.apply(report(9, AgentEvent::PromptSubmitted));
        registry.apply(report(
            11,
            AgentEvent::PermissionRequested(step("Bash", "e")),
        ));
        assert_eq!(
            registry.apply(started(10, "third")),
            AgentReportOutcome::Ignored
        );
        registry.apply(finished(12, "third"));
        assert_eq!(activity(&registry), AgentActivity::Working);
    }

    #[test]
    fn idle_and_interrupts_end_turns_that_never_stopped_but_keep_failures() {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        registry.apply(report(
            2,
            AgentEvent::PermissionRequested(step("Write", "a")),
        ));
        registry.apply(report(3, AgentEvent::Idle));
        assert_eq!(
            activity(&registry),
            AgentActivity::Done(Some(AgentTurnEnding::Aborted))
        );

        registry.apply(report(4, AgentEvent::PromptSubmitted));
        registry.apply(report(
            5,
            AgentEvent::ToolFinished {
                tool_use: None,
                interrupted: true,
                by_subagent: false,
            },
        ));
        assert_eq!(
            activity(&registry),
            AgentActivity::Done(Some(AgentTurnEnding::Aborted))
        );

        let failure = AgentFailure {
            kind: text("overloaded"),
            message: AgentText::from_text("API Error: 529"),
        };
        registry.apply(report(6, AgentEvent::PromptSubmitted));
        assert_eq!(
            registry.apply(report(7, AgentEvent::TurnFailed(failure.clone()))),
            AgentReportOutcome::RaisesAttention
        );
        assert_eq!(
            registry.apply(report(8, AgentEvent::Idle)),
            AgentReportOutcome::Unchanged
        );
        assert_eq!(activity(&registry), AgentActivity::Errored(failure));
    }

    #[test]
    fn late_reports_and_unregistering_events_are_ignored() {
        let mut registry = AgentRegistry::default();
        assert_eq!(
            registry.apply(report(1, AgentEvent::Idle)),
            AgentReportOutcome::Ignored
        );
        let context = AgentContextUse::try_new(40).unwrap();
        assert_eq!(
            registry.apply(report(1, measured(context))),
            AgentReportOutcome::Ignored
        );
        assert!(registry.is_empty());
        registry.apply(report(5, stopped()));
        assert_eq!(
            registry.apply(report(4, AgentEvent::PromptSubmitted)),
            AgentReportOutcome::Ignored
        );
        assert_eq!(
            activity(&registry),
            AgentActivity::Done(Some(AgentTurnEnding::Answered))
        );
        assert_eq!(
            registry.apply(report(6, measured(context))),
            AgentReportOutcome::Changed
        );
        assert_eq!(
            registry.apply(report(7, AgentEvent::SessionEnded)),
            AgentReportOutcome::Changed
        );
        assert!(registry.is_empty());
    }

    #[test]
    fn context_measurements_keep_their_own_order() {
        let mut registry = AgentRegistry::default();
        let context = |percent| measured(AgentContextUse::try_new(percent).unwrap());
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        assert_eq!(
            registry.apply(report(5, context(30))),
            AgentReportOutcome::Changed
        );
        assert_eq!(
            registry.apply(report(
                4,
                AgentEvent::PermissionRequested(step("Write", "a"))
            )),
            AgentReportOutcome::RaisesAttention
        );
        assert_eq!(
            registry.apply(report(3, context(20))),
            AgentReportOutcome::Ignored
        );
        let record = &registry.agents[&conversation("main")];
        assert_eq!(
            record.status_line.context.map(AgentContextUse::percent),
            Some(30)
        );
    }

    #[test]
    fn a_new_conversation_takes_over_its_pane_unless_it_is_older() {
        let mut registry = AgentRegistry::default();
        registry.apply(report_in("old", 1, 5, AgentEvent::PromptSubmitted));
        assert_eq!(
            registry.apply(report_in("stale", 1, 4, AgentEvent::SessionStarted)),
            AgentReportOutcome::Ignored
        );
        registry.apply(report_in("new", 1, 6, AgentEvent::SessionStarted));
        let conversations: Vec<_> = registry.agents.keys().map(AsRef::as_ref).collect();
        assert_eq!(conversations, ["new"]);
    }

    #[test]
    fn the_agent_bound_rejects_new_conversations() {
        let mut registry = AgentRegistry::default();
        for pane in 0..u32::try_from(AGENTS_MAX).unwrap() {
            let name = format!("agent-{pane}");
            registry.apply(report_in(&name, pane, 1, AgentEvent::SessionStarted));
        }
        assert_eq!(
            registry.apply(report_in("extra", 9999, 1, AgentEvent::SessionStarted)),
            AgentReportOutcome::Ignored
        );
    }

    #[test]
    fn panes_name_sessions_and_expire_agents_that_left_them() {
        let mut registry = AgentRegistry::default();
        registry.apply(report_in("closed", 1, 1, AgentEvent::SessionStarted));
        registry.apply(report_in("exited", 2, 1, AgentEvent::SessionStarted));
        registry.apply(report_in("shim", 3, 1, AgentEvent::SessionStarted));
        assert_eq!(registry.statuses().as_slice(), []);
        assert!(observe(
            &mut registry,
            &[
                (1, "work", "claude"),
                (2, "work-1", "claude"),
                (3, "notes", "sh")
            ]
        ));
        assert_eq!(registry.statuses().as_slice().len(), 3);
        assert!(observe(
            &mut registry,
            &[(2, "work-1", "zsh"), (3, "notes", "sh")]
        ));
        let sessions: Vec<_> = registry
            .statuses()
            .as_slice()
            .iter()
            .map(|agent| agent.session.to_string())
            .collect();
        assert_eq!(sessions, ["notes"]);
        assert!(!observe(&mut registry, &[(3, "notes", "sh")]));
    }

    #[test]
    fn a_shell_observed_during_startup_does_not_hide_the_agents_later_exit() {
        let mut registry = AgentRegistry::default();
        registry.apply(AgentReport {
            harness: AgentHarness::Codex,
            ..report(1, AgentEvent::PromptSubmitted)
        });
        observe(&mut registry, &[(1, "orchard", "sh")]);
        observe(&mut registry, &[(1, "orchard", "codex")]);
        assert_eq!(registry.statuses().as_slice().len(), 1);

        assert!(observe(&mut registry, &[(1, "orchard", "sh")]));
        assert_eq!(registry.statuses().as_slice(), []);
    }

    #[test]
    fn a_late_tool_completion_keeps_an_ended_codex_turn_finished() {
        let failure = AgentFailure {
            kind: text("unavailable"),
            message: AgentText::from_text("Service unavailable"),
        };
        for (ending, expected) in [
            (
                stopped(),
                AgentActivity::Done(Some(AgentTurnEnding::Answered)),
            ),
            (
                AgentEvent::Idle,
                AgentActivity::Done(Some(AgentTurnEnding::Aborted)),
            ),
            (
                AgentEvent::TurnFailed(failure.clone()),
                AgentActivity::Errored(failure),
            ),
        ] {
            let codex_report = |at, event| AgentReport {
                harness: AgentHarness::Codex,
                ..report(at, event)
            };
            let mut registry = AgentRegistry::default();
            registry.apply(codex_report(1, AgentEvent::PromptSubmitted));
            registry.apply(codex_report(2, tool_started("call-1", "Bash", false)));
            registry.apply(codex_report(3, ending));

            assert_eq!(
                registry.apply(codex_report(4, tool_finished("call-1", false))),
                AgentReportOutcome::Unchanged
            );
            let done = status(&mut registry);
            assert_eq!(done.activity, expected);
            assert_eq!(done.step, None);
            assert_eq!(done.running_tool, None);
            assert_eq!(done.harness, AgentHarness::Codex);
        }
    }

    #[test]
    fn statuses_name_linked_tasks_with_their_resolved_summaries() {
        let mut registry = AgentRegistry::default();
        let id = AgentTaskId::try_new("MUX-0290".to_owned()).unwrap();
        let mut started = report(1, AgentEvent::SessionStarted);
        started.tasks = AgentTaskIds::try_new(vec![id.clone()]).unwrap();
        registry.apply(started);
        observe(&mut registry, &[(1, "mimux", "claude")]);
        let summary = AgentTaskSummary {
            title: text("agents: report state"),
            status: text("active"),
        };
        assert!(registry.set_task_summary(id.clone(), Some(summary.clone())));
        assert!(!registry.set_task_summary(id.clone(), Some(summary.clone())));
        let other = AgentTaskId::try_new("MUX-1".to_owned()).unwrap();
        assert!(!registry.set_task_summary(other, Some(summary.clone())));
        assert_eq!(
            registry.statuses().as_slice()[0].tasks,
            [AgentTask {
                id,
                summary: Some(summary)
            }]
        );
    }

    fn tool_started(id: &str, tool: &str, by_subagent: bool) -> AgentEvent {
        AgentEvent::ToolStarted {
            step: step(tool, id),
            tool_use: tool_use(id),
            by_subagent,
        }
    }

    fn tool_finished(id: &str, by_subagent: bool) -> AgentEvent {
        AgentEvent::ToolFinished {
            tool_use: tool_use(id),
            interrupted: false,
            by_subagent,
        }
    }

    fn subagent(raw: &str) -> AgentSubagentId {
        AgentSubagentId::try_new(raw.to_owned()).unwrap()
    }

    /// The agent as clients see it, once a pane inspection named its session.
    fn status(registry: &mut AgentRegistry) -> AgentStatus {
        observe(registry, &[(1, "alpha", "claude")]);
        registry.statuses().into_vec().remove(0)
    }

    #[test]
    fn the_main_threads_running_call_and_answer_follow_its_hooks_outside_the_revision() {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        let revision = registry.agents[&conversation("main")].revision();
        registry.apply(report(2, AgentEvent::AnswerStarted));
        assert!(status(&mut registry).answering);
        registry.apply(report(3, tool_started("call-1", "Read", false)));
        registry.apply(report(4, tool_started("call-2", "Bash", false)));
        let working = status(&mut registry);
        assert!(!working.answering);
        assert_eq!(working.running_tool.unwrap().as_ref(), "Bash");
        registry.apply(report(5, tool_finished("call-2", false)));
        assert_eq!(status(&mut registry).running_tool.unwrap().as_ref(), "Read");
        registry.apply(report(6, tool_finished("call-1", false)));
        registry.apply(report(7, AgentEvent::AnswerStarted));
        let answering = status(&mut registry);
        assert_eq!(answering.running_tool, None);
        assert!(answering.answering);
        assert_eq!(answering.activity_revision, revision);
        registry.apply(report(8, AgentEvent::AnswerFinished));
        assert!(!status(&mut registry).answering);
        registry.apply(report(9, AgentEvent::AnswerStarted));
        registry.apply(report(10, stopped()));
        let done = status(&mut registry);
        assert!(!done.answering);
        assert_eq!(
            done.activity,
            AgentActivity::Done(Some(AgentTurnEnding::Answered))
        );
    }

    #[test]
    fn a_subagents_calls_show_as_the_step_without_moving_the_main_thread() {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        registry.apply(report(2, tool_started("call-1", "Agent", false)));
        registry.apply(report(3, tool_started("sub-1", "Grep", true)));
        let delegating = status(&mut registry);
        assert_eq!(delegating.step.unwrap().tool.as_ref(), "Grep");
        assert_eq!(delegating.running_tool.unwrap().as_ref(), "Agent");
        registry.apply(report(4, tool_finished("sub-1", true)));
        assert_eq!(
            status(&mut registry).running_tool.unwrap().as_ref(),
            "Agent"
        );
        registry.apply(report(5, stopped()));
        assert_eq!(
            registry.apply(report(6, tool_started("sub-2", "Read", true))),
            AgentReportOutcome::Unchanged
        );
        assert_eq!(
            registry.apply(report(7, tool_finished("sub-2", true))),
            AgentReportOutcome::Unchanged
        );
        let done = status(&mut registry);
        assert_eq!(done.step, None);
        assert_eq!(
            done.activity,
            AgentActivity::Done(Some(AgentTurnEnding::Answered))
        );
    }

    #[test]
    fn subagents_count_while_running_and_each_stopped_turn_lists_the_rest() {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        registry.apply(report(2, AgentEvent::SubagentStarted(subagent("a"))));
        registry.apply(report(3, AgentEvent::SubagentStarted(subagent("b"))));
        // A stop that arrives before its start keeps the subagent stopped.
        registry.apply(report(5, AgentEvent::SubagentStopped(subagent("c"))));
        registry.apply(report(4, AgentEvent::SubagentStarted(subagent("c"))));
        assert_eq!(status(&mut registry).live_subagents, 2);
        // A turn whose subagents still work has not finished for its owner yet.
        assert_eq!(
            registry.apply(report(
                6,
                AgentEvent::TurnStopped {
                    background_subagents: Some(AgentSubagentIds::from_ids([subagent("b")])),
                },
            )),
            AgentReportOutcome::Changed
        );
        assert_eq!(status(&mut registry).live_subagents, 1);
        // A start older than the stopped turn's list is covered by it.
        registry.apply(report(5, AgentEvent::SubagentStarted(subagent("d"))));
        assert_eq!(status(&mut registry).live_subagents, 1);
        assert_eq!(
            registry.apply(report(7, AgentEvent::SubagentStopped(subagent("b")))),
            AgentReportOutcome::Changed
        );
        assert_eq!(status(&mut registry).live_subagents, 0);
    }

    #[test]
    fn turns_end_answered_or_aborted_and_idle_keeps_the_ending() {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        registry.apply(report(2, stopped()));
        assert_eq!(
            registry.apply(report(3, AgentEvent::Idle)),
            AgentReportOutcome::Unchanged
        );
        assert_eq!(
            activity(&registry),
            AgentActivity::Done(Some(AgentTurnEnding::Answered))
        );
        registry.apply(report(4, AgentEvent::PromptSubmitted));
        assert_eq!(
            registry.apply(report(5, AgentEvent::Idle)),
            AgentReportOutcome::Changed
        );
        assert_eq!(
            activity(&registry),
            AgentActivity::Done(Some(AgentTurnEnding::Aborted))
        );
    }

    #[test]
    fn an_agent_shows_the_harness_its_reports_name() {
        let mut registry = AgentRegistry::default();
        registry.apply(AgentReport {
            harness: AgentHarness::Codex,
            ..report(1, AgentEvent::PromptSubmitted)
        });
        assert_eq!(status(&mut registry).harness, AgentHarness::Codex);
    }

    #[test]
    fn the_status_line_measures_the_cache_tokens_and_title_and_keeps_unmeasured_context() {
        let mut registry = AgentRegistry::default();
        registry.apply(AgentReport {
            claude_home: ClaudeHome::try_new("/home/ana/.claude-work".to_owned()).ok(),
            ..report(1, AgentEvent::PromptSubmitted)
        });
        let cache = AgentPromptCache {
            ttl: AgentCacheTtl::OneHour,
            expires_at: AgentTime::from_unix_micros(3_600_000_000),
        };
        registry.apply(report(
            3,
            AgentEvent::StatusMeasured(AgentStatusLine {
                context: AgentContextUse::try_new(40).ok(),
                context_tokens: Some(AgentContextTokens::new(150_000)),
                prompt_cache: Some(cache),
                session_name: Some(text("Plan the raised bed")),
            }),
        ));
        let measured = status(&mut registry);
        assert_eq!(measured.title.unwrap().as_ref(), "Plan the raised bed");
        assert_eq!(measured.prompt_cache, Some(cache));
        assert_eq!(
            measured.context_tokens,
            Some(AgentContextTokens::new(150_000))
        );
        assert_eq!(
            measured.claude_home.unwrap().as_ref(),
            "/home/ana/.claude-work"
        );
        registry.apply(report(
            4,
            AgentEvent::StatusMeasured(AgentStatusLine {
                session_name: Some(text("orchard")),
                ..AgentStatusLine::default()
            }),
        ));
        let renamed = status(&mut registry);
        assert_eq!(renamed.title.unwrap().as_ref(), "orchard");
        assert_eq!(renamed.prompt_cache, None);
        assert_eq!(renamed.context.map(AgentContextUse::percent), Some(40));
    }

    #[test]
    fn a_calls_late_end_still_retires_it() {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        registry.apply(report(2, tool_started("call-1", "Read", false)));
        registry.apply(report(3, tool_started("call-2", "Grep", false)));
        registry.apply(report(5, tool_finished("call-2", false)));
        assert_eq!(
            registry.apply(report(4, tool_finished("call-1", false))),
            AgentReportOutcome::Changed
        );
        assert_eq!(status(&mut registry).running_tool, None);
        assert_eq!(
            registry.apply(report(4, tool_finished("call-1", false))),
            AgentReportOutcome::Ignored
        );
    }

    #[test]
    fn a_background_subagents_permission_returns_its_done_parent_to_done() {
        let answered = AgentActivity::Done(Some(AgentTurnEnding::Answered));
        let waiting_after_turn = || {
            let mut registry = AgentRegistry::default();
            registry.apply(report(1, AgentEvent::PromptSubmitted));
            registry.apply(report(2, stopped()));
            registry.apply(report(3, tool_started("sub-1", "Bash", true)));
            assert_eq!(
                registry.apply(report(
                    4,
                    AgentEvent::PermissionRequested(step("Bash", "sub-1"))
                )),
                AgentReportOutcome::RaisesAttention
            );
            registry
        };

        let mut finished = waiting_after_turn();
        finished.apply(report(5, tool_finished("sub-1", true)));
        assert_eq!(activity(&finished), answered);

        for answer in [AgentAnswer::AllowOnce, AgentAnswer::Deny] {
            let mut registry = waiting_after_turn();
            let revision = registry.agents[&conversation("main")].revision();
            registry.record_answer(
                &conversation("main"),
                revision,
                &answer,
                AgentTime::from_unix_micros(5),
            );
            assert_eq!(activity(&registry), answered, "{answer:?}");
        }
    }

    #[test]
    fn a_request_that_registers_an_agent_resumes_its_turn() {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, tool_started("call-1", "Bash", false)));
        registry.apply(report(
            2,
            AgentEvent::PermissionRequested(step("Bash", "call-1")),
        ));
        registry.apply(report(3, tool_finished("call-1", false)));
        assert_eq!(activity(&registry), AgentActivity::Working);

        let mut registered = AgentRegistry::default();
        registered.apply(report(
            1,
            AgentEvent::PermissionRequested(step("Bash", "call-1")),
        ));
        registered.apply(report(2, tool_finished("call-1", false)));
        assert_eq!(activity(&registered), AgentActivity::Working);
    }
}
