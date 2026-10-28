//! Folds agent reports into each agent's activity.

use std::collections::{BTreeSet, HashMap};

use super::{
    AGENTS_MAX, AgentActivity, AgentActivityRevision, AgentContextUse, AgentConversationId,
    AgentEvent, AgentPending, AgentReport, AgentStatus, AgentStatuses, AgentStep, AgentTask,
    AgentTaskId, AgentTaskIds, AgentTaskSummary, AgentTime, AgentToolName, AgentToolUseId,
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
    /// The agent started waiting on its owner, or its turn failed.
    NeedsOwner,
}

impl AgentReportOutcome {
    #[must_use]
    pub const fn changed(self) -> bool {
        matches!(self, Self::Changed | Self::NeedsOwner)
    }
}

/// One pane of the default tmux server, as an inspection found it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentPaneObservation {
    pub pane: TerminalPaneId,
    pub session: SessionName,
    pub foreground: TerminalForeground,
}

#[derive(Clone, Debug)]
pub(super) struct AgentRecord {
    pub(super) pane: TerminalPaneId,
    session: Option<SessionName>,
    /// The pane's foreground once the agent was seen in it; a later shell means it exited.
    foreground_initial: Option<TerminalForeground>,
    pub(super) activity: AgentActivity,
    revision: AgentActivityRevision,
    /// The call a pending request waits on, whose end answers it.
    awaited_tool_use: Option<AgentToolUseId>,
    /// The latest started call, which a permission request for the same tool waits on.
    started_tool_use: Option<(AgentToolName, AgentToolUseId)>,
    step: Option<AgentStep>,
    turn_started_at: Option<AgentTime>,
    activity_changed_at: AgentTime,
    reported_at: AgentTime,
    context: Option<AgentContextUse>,
    context_measured_at: Option<AgentTime>,
    tasks: AgentTaskIds,
}

impl AgentRecord {
    fn new(pane: TerminalPaneId, at: AgentTime, tasks: AgentTaskIds) -> Self {
        Self {
            pane,
            session: None,
            foreground_initial: None,
            activity: AgentActivity::Done,
            revision: AgentActivityRevision::default(),
            awaited_tool_use: None,
            started_tool_use: None,
            step: None,
            turn_started_at: None,
            activity_changed_at: at,
            reported_at: at,
            context: None,
            context_measured_at: None,
            tasks,
        }
    }

    pub(super) const fn revision(&self) -> AgentActivityRevision {
        self.revision
    }

    /// Returns whether the activity changed, and whether the change needs the owner.
    pub(super) fn set_activity(&mut self, activity: AgentActivity, at: AgentTime) -> (bool, bool) {
        if self.activity == activity {
            return (false, false);
        }
        let needs_owner = activity.needs_owner();
        if !matches!(activity, AgentActivity::Waiting(_)) {
            self.awaited_tool_use = None;
        }
        self.activity = activity;
        self.revision = self.revision.next();
        self.activity_changed_at = at;
        (true, needs_owner)
    }

    pub(super) fn end_turn(&mut self, activity: AgentActivity, at: AgentTime) -> (bool, bool) {
        self.started_tool_use = None;
        let step_changed = self.step.take().is_some();
        let (changed, needs_owner) = self.set_activity(activity, at);
        (changed || step_changed, needs_owner)
    }

    fn wait(
        &mut self,
        pending: AgentPending,
        awaited: Option<AgentToolUseId>,
        at: AgentTime,
    ) -> (bool, bool) {
        let result = self.set_activity(AgentActivity::Waiting(pending), at);
        if result.0 {
            self.awaited_tool_use = awaited;
        }
        result
    }

    fn apply(&mut self, event: AgentEvent, at: AgentTime) -> (bool, bool) {
        match event {
            // The registry applies session ends and context measurements without the record.
            AgentEvent::SessionStarted
            | AgentEvent::SessionEnded
            | AgentEvent::ContextMeasured(_) => (false, false),
            AgentEvent::PromptSubmitted => {
                let restarted = self.turn_started_at != Some(at) || self.step.is_some();
                self.turn_started_at = Some(at);
                self.step = None;
                // A call denied in the terminal never reports its end.
                self.started_tool_use = None;
                let (changed, needs_owner) = self.set_activity(AgentActivity::Working, at);
                (changed || restarted, needs_owner)
            }
            AgentEvent::ToolStarted { step, tool_use } => {
                if let Some(tool_use) = tool_use {
                    self.started_tool_use = Some((step.tool.clone(), tool_use));
                }
                let step_changed = self.step.as_ref() != Some(&step);
                self.step = Some(step);
                if self.turn_started_at.is_none() {
                    self.turn_started_at = Some(at);
                }
                if matches!(self.activity, AgentActivity::Waiting(_)) {
                    return (step_changed, false);
                }
                let (changed, needs_owner) = self.set_activity(AgentActivity::Working, at);
                (changed || step_changed, needs_owner)
            }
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
            } => {
                if interrupted {
                    return self.end_turn(AgentActivity::Done, at);
                }
                if self
                    .started_tool_use
                    .as_ref()
                    .is_some_and(|(_, started)| tool_use.as_ref() == Some(started))
                {
                    self.started_tool_use = None;
                }
                let answers_pending = self
                    .awaited_tool_use
                    .as_ref()
                    .is_none_or(|awaited| tool_use.as_ref() == Some(awaited));
                if matches!(self.activity, AgentActivity::Waiting(_)) && !answers_pending {
                    return (false, false);
                }
                self.set_activity(AgentActivity::Working, at)
            }
            AgentEvent::Idle => {
                if matches!(self.activity, AgentActivity::Errored(_)) {
                    return (false, false);
                }
                self.end_turn(AgentActivity::Done, at)
            }
            AgentEvent::InputRequested(message) => {
                if matches!(self.activity, AgentActivity::Waiting(_)) {
                    return (false, false);
                }
                self.wait(AgentPending::Input(message), None, at)
            }
            AgentEvent::TurnStopped => self.end_turn(AgentActivity::Done, at),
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
            event,
        } = report;
        if let AgentEvent::ContextMeasured(context) = event {
            return self.measure_context(&conversation, observed_at, context);
        }
        let known = self.agents.get(&conversation);
        if known.is_some_and(|record| observed_at < record.reported_at) {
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
            .or_insert_with(|| AgentRecord::new(pane, observed_at, tasks.clone()));
        record.reported_at = observed_at;
        if record.pane != pane {
            record.pane = pane;
            record.session = None;
            record.foreground_initial = None;
        }
        let tasks_changed = record.tasks != tasks;
        record.tasks = tasks;
        let (changed, needs_owner) = record.apply(event, observed_at);
        if needs_owner {
            AgentReportOutcome::NeedsOwner
        } else if changed || tasks_changed || pane_changed {
            AgentReportOutcome::Changed
        } else {
            AgentReportOutcome::Unchanged
        }
    }

    /// Records a known agent's context use. The status line runs beside the hooks, so its
    /// measurements keep their own order and never make an activity report look stale.
    fn measure_context(
        &mut self,
        conversation: &AgentConversationId,
        at: AgentTime,
        context: AgentContextUse,
    ) -> AgentReportOutcome {
        let Some(record) = self.agents.get_mut(conversation) else {
            return AgentReportOutcome::Ignored;
        };
        if record
            .context_measured_at
            .is_some_and(|measured| at < measured)
        {
            return AgentReportOutcome::Ignored;
        }
        record.context_measured_at = Some(at);
        if record.context == Some(context) {
            return AgentReportOutcome::Unchanged;
        }
        record.context = Some(context);
        AgentReportOutcome::Changed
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
            let initial = record
                .foreground_initial
                .get_or_insert_with(|| observation.foreground.clone());
            if observation.foreground == TerminalForeground::Shell
                && *initial != TerminalForeground::Shell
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
                    context: record.context,
                    tasks: record
                        .tasks
                        .as_slice()
                        .iter()
                        .map(|id| AgentTask {
                            id: id.clone(),
                            summary: self.task_summaries.get(id).cloned(),
                        })
                        .collect(),
                })
            })
            .collect();
        AgentStatuses::sorted(agents)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::{AgentFailure, AgentQuestion, AgentQuestions, AgentText};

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
            event,
        }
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
        assert_eq!(activity(&registry), AgentActivity::Done);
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
            },
        ));
        assert_eq!(
            registry.apply(report(4, AgentEvent::PermissionRequested(write.clone()))),
            AgentReportOutcome::NeedsOwner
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
            },
        ));
        assert_eq!(activity(&registry), AgentActivity::Working);
        registry.apply(report(7, AgentEvent::TurnStopped));
        assert_eq!(activity(&registry), AgentActivity::Done);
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
                },
            )
        };
        let finished = |at, id| {
            report(
                at,
                AgentEvent::ToolFinished {
                    tool_use: tool_use(id),
                    interrupted: false,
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
        assert_eq!(activity(&registry), AgentActivity::Done);

        registry.apply(report(4, AgentEvent::PromptSubmitted));
        registry.apply(report(
            5,
            AgentEvent::ToolFinished {
                tool_use: None,
                interrupted: true,
            },
        ));
        assert_eq!(activity(&registry), AgentActivity::Done);

        let failure = AgentFailure {
            kind: text("overloaded"),
            message: AgentText::from_text("API Error: 529"),
        };
        registry.apply(report(6, AgentEvent::PromptSubmitted));
        assert_eq!(
            registry.apply(report(7, AgentEvent::TurnFailed(failure.clone()))),
            AgentReportOutcome::NeedsOwner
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
            registry.apply(report(1, AgentEvent::ContextMeasured(context))),
            AgentReportOutcome::Ignored
        );
        assert!(registry.is_empty());
        registry.apply(report(5, AgentEvent::TurnStopped));
        assert_eq!(
            registry.apply(report(4, AgentEvent::PromptSubmitted)),
            AgentReportOutcome::Ignored
        );
        assert_eq!(activity(&registry), AgentActivity::Done);
        assert_eq!(
            registry.apply(report(6, AgentEvent::ContextMeasured(context))),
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
        let context =
            |percent| AgentEvent::ContextMeasured(AgentContextUse::try_new(percent).unwrap());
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
            AgentReportOutcome::NeedsOwner
        );
        assert_eq!(
            registry.apply(report(3, context(20))),
            AgentReportOutcome::Ignored
        );
        let record = &registry.agents[&conversation("main")];
        assert_eq!(record.context.map(AgentContextUse::percent), Some(30));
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
}
