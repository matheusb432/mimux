//! Folds agent reports into each agent's activity, and tracks which threads changed durably
//! since a write-behind store last drained them.

use std::collections::{BTreeSet, HashMap, HashSet};

pub use reconciliation::{AgentProcessLiveness, ClaudeLiveSession, ClaudeSessionStatus};

use super::{
    AGENTS_MAX, AgentActivity, AgentActivityRevision, AgentEvent, AgentHostName, AgentOwnerEpoch,
    AgentPending, AgentReport, AgentSessionEndReason, AgentSessionStartSource, AgentStatus,
    AgentStatusLine, AgentStatuses, AgentStep, AgentSubagents, AgentTask, AgentTaskId,
    AgentTaskIds, AgentTaskSummary, AgentThread, AgentThreadAdoption, AgentThreadEnd,
    AgentThreadEndReason, AgentThreadKey, AgentThreadOwnership, AgentThreadVersion, AgentTime,
    AgentToolName, AgentToolUseId, AgentTurnEnding, AgentWorkingDirectory, ClaudeHome,
    thread::runs_nothing,
};
use crate::{
    SessionName,
    terminal_activity::{TerminalForeground, TerminalPaneId},
};

mod reconciliation;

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
/// Bounds the ended threads held for the next drain; the earliest end drops first while nothing
/// drains them.
const AGENT_ENDED_THREADS_UNDRAINED_MAX: usize = 4 * AGENTS_MAX;

impl From<AgentSessionEndReason> for AgentThreadEndReason {
    fn from(reason: AgentSessionEndReason) -> Self {
        match reason {
            AgentSessionEndReason::Clear => Self::Clear,
            AgentSessionEndReason::Other => Self::SessionEnd,
        }
    }
}

/// Why the thread in a pane that `event` takes over ends.
const fn displaced_reason(event: &AgentEvent) -> AgentThreadEndReason {
    match event {
        AgentEvent::SessionStarted(AgentSessionStartSource::Clear) => AgentThreadEndReason::Clear,
        _ => AgentThreadEndReason::Replaced,
    }
}

#[derive(Clone, Debug)]
pub(super) struct AgentRecord {
    pub(super) pane: TerminalPaneId,
    session: Option<SessionName>,
    working_directory: Option<AgentWorkingDirectory>,
    /// Whether a command has run in the pane; a later shell means the agent exited.
    foreground_command_observed: bool,
    pub(super) activity: AgentActivity,
    revision: AgentActivityRevision,
    owner_epoch: AgentOwnerEpoch,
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
    claude_home: Option<ClaudeHome>,
    first_seen_at: AgentTime,
    ended: Option<AgentThreadEnd>,
}

/// What a drain persists of a record, but the context, tokens, and report time, which ride
/// along with its next durable change.
#[derive(Eq, PartialEq)]
struct AgentRecordDurable {
    pane: TerminalPaneId,
    session: Option<SessionName>,
    working_directory: Option<AgentWorkingDirectory>,
    claude_home: Option<ClaudeHome>,
    title: Option<super::AgentText>,
    tasks: AgentTaskIds,
    activity: AgentActivity,
    version: AgentThreadVersion,
    turn_started_at: Option<AgentTime>,
    activity_changed_at: AgentTime,
    subagents: AgentSubagents,
    first_seen_at: AgentTime,
}

impl AgentRecord {
    fn new(pane: TerminalPaneId, at: AgentTime) -> Self {
        Self {
            pane,
            session: None,
            working_directory: None,
            foreground_command_observed: false,
            activity: AgentActivity::Done(None),
            revision: AgentActivityRevision::default(),
            owner_epoch: AgentOwnerEpoch::default(),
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
            claude_home: None,
            first_seen_at: at,
            ended: None,
        }
    }

    /// A thread this host registers at `now` with no row of it held, from a report or a
    /// session it recovers, at the first epoch it mints.
    fn registered(pane: TerminalPaneId, at: AgentTime, now: AgentTime) -> Self {
        Self {
            owner_epoch: AgentOwnerEpoch::default().after(now),
            ..Self::new(pane, at)
        }
    }

    /// The record a stored thread holds again; what only a running turn needs starts empty.
    fn from_thread(thread: AgentThread) -> (AgentThreadKey, Self) {
        let AgentThread {
            key,
            owner: _,
            version,
            session,
            pane,
            working_directory,
            claude_home,
            title,
            tasks,
            activity,
            turn_started_at,
            activity_changed_at,
            reported_at,
            context,
            context_tokens,
            subagents,
            first_seen_at,
            ended,
        } = thread;
        let record = Self {
            session,
            working_directory,
            activity,
            revision: version.activity_revision,
            owner_epoch: version.owner_epoch,
            subagents,
            turn_started_at,
            activity_changed_at,
            reported_at,
            status_line: AgentStatusLine {
                context,
                context_tokens,
                prompt_cache: None,
                session_name: title,
            },
            tasks,
            claude_home,
            first_seen_at,
            ended,
            ..Self::new(pane, reported_at)
        };
        (key, record)
    }

    /// The record as `owner`'s row of thread `key`.
    fn thread(&self, key: &AgentThreadKey, owner: &AgentHostName) -> AgentThread {
        AgentThread {
            key: key.clone(),
            owner: owner.clone(),
            version: self.version(),
            session: self.session.clone(),
            pane: self.pane,
            working_directory: self.working_directory.clone(),
            claude_home: self.claude_home.clone(),
            title: self.status_line.session_name.clone(),
            tasks: self.tasks.clone(),
            activity: self.activity.clone(),
            turn_started_at: self.turn_started_at,
            activity_changed_at: self.activity_changed_at,
            reported_at: self.reported_at,
            context: self.status_line.context,
            context_tokens: self.status_line.context_tokens,
            subagents: self.subagents.clone(),
            first_seen_at: self.first_seen_at,
            ended: self.ended,
        }
    }

    fn durable(&self) -> AgentRecordDurable {
        AgentRecordDurable {
            pane: self.pane,
            session: self.session.clone(),
            working_directory: self.working_directory.clone(),
            claude_home: self.claude_home.clone(),
            title: self.status_line.session_name.clone(),
            tasks: self.tasks.clone(),
            activity: self.activity.clone(),
            version: self.version(),
            turn_started_at: self.turn_started_at,
            activity_changed_at: self.activity_changed_at,
            subagents: self.subagents.clone(),
            first_seen_at: self.first_seen_at,
        }
    }

    const fn version(&self) -> AgentThreadVersion {
        AgentThreadVersion {
            owner_epoch: self.owner_epoch,
            activity_revision: self.revision,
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
            AgentEvent::SessionStarted(_)
            | AgentEvent::SessionEnded(_)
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
                subagent,
            } => self.start_call(step, tool_use, subagent.is_some(), at),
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
                subagent,
            } => self.finish_call(tool_use.as_ref(), interrupted, subagent.is_some(), at),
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

    /// Ends the thread, which no longer waits on its subagents.
    fn end(&mut self, end: AgentThreadEnd) {
        self.ended = Some(end);
        self.subagents.end();
    }

    /// Takes the ended thread up again at `now`, at a later epoch.
    fn revive(&mut self, now: AgentTime) {
        self.ended = None;
        self.owner_epoch = self.owner_epoch.after(now);
    }
}

/// This machine's agents, folded from their reports and named after their panes' sessions, and
/// the threads that changed durably since the last drain.
#[derive(Clone, Debug, Default)]
pub struct AgentRegistry {
    /// Threads that have not ended.
    pub(super) agents: HashMap<AgentThreadKey, AgentRecord>,
    /// Threads that ended since the last drain, at most [`AGENT_ENDED_THREADS_UNDRAINED_MAX`].
    ended: HashMap<AgentThreadKey, AgentRecord>,
    /// Live threads that changed durably since the last drain.
    dirty: HashSet<AgentThreadKey>,
    task_summaries: HashMap<AgentTaskId, AgentTaskSummary>,
}

impl AgentRegistry {
    /// Applies a report, minting the epochs it takes threads up at as of its own time. A thread
    /// that ended here since the last drain revives on activity after its end; any other thread
    /// the registry does not hold registers as new when its event can.
    pub fn apply(&mut self, report: AgentReport) -> AgentReportOutcome {
        let now = report.observed_at;
        self.apply_adopting(report, AgentThreadAdoption::Fresh, now)
    }

    /// Applies a report for a thread the registry may not hold, taking it up as `adoption`
    /// decided from the thread's stored row. A thread that ended here since the last drain
    /// revives from what the registry holds instead, which is newer than its row. A thread it
    /// registers or revives takes the epoch this host mints at `now`.
    pub fn apply_adopting(
        &mut self,
        report: AgentReport,
        adoption: AgentThreadAdoption,
        now: AgentTime,
    ) -> AgentReportOutcome {
        let key = report.thread.clone();
        let adopted = if self.agents.contains_key(&key) {
            false
        } else {
            match self.adopt(&report, adoption, now) {
                Some(adopted) => adopted,
                None => return AgentReportOutcome::Ignored,
            }
        };
        let outcome = self.tracking(&key, |registry| registry.fold(report, now));
        if adopted && !outcome.changed() {
            AgentReportOutcome::Changed
        } else {
            outcome
        }
    }

    /// Holds the thread `report` names live again when `adoption` or the ended threads take it
    /// up, at the report's pane. Returns whether it did, or `None` when the report is ignored.
    fn adopt(
        &mut self,
        report: &AgentReport,
        adoption: AgentThreadAdoption,
        now: AgentTime,
    ) -> Option<bool> {
        let key = &report.thread;
        let displacing = displaced_reason(&report.event);
        if let Some(ended) = self.ended.get(key) {
            if !ended.ended.is_some_and(|end| end.revived_by(report)) {
                return None;
            }
            let mut record = self.ended.remove(key)?;
            if !self.claim_pane(key, report.pane, report.observed_at, displacing) {
                self.ended.insert(key.clone(), record);
                return None;
            }
            record.revive(now);
            self.hold(key.clone(), record, report.pane);
            self.dirty.insert(key.clone());
            return Some(true);
        }
        let (thread, changed) = match adoption {
            AgentThreadAdoption::Fresh => return Some(false),
            AgentThreadAdoption::Refused => return None,
            AgentThreadAdoption::Restore(thread) => (thread, false),
            AgentThreadAdoption::Revive(thread) | AgentThreadAdoption::Claim(thread) => {
                (thread, true)
            }
        };
        if thread.key != *key
            || thread.ended.is_some()
            || !self.claim_pane(key, report.pane, report.observed_at, displacing)
        {
            return None;
        }
        let (key, record) = AgentRecord::from_thread(thread);
        self.hold(key.clone(), record, report.pane);
        if changed {
            self.dirty.insert(key);
        }
        Some(true)
    }

    /// Holds `record` live in `pane`, whose session an inspection names again if it moved.
    fn hold(&mut self, key: AgentThreadKey, mut record: AgentRecord, pane: TerminalPaneId) {
        if record.pane != pane {
            record.pane = pane;
            record.session = None;
            record.foreground_command_observed = false;
        }
        self.agents.insert(key, record);
    }

    /// Holds `thread` again, as a startup does with this host's threads that had not ended,
    /// unless the registry knows it, it ended, another agent reported from its pane later, or
    /// the bound leaves no room. Its agent ran in its pane before the restart, so a shell there
    /// means it exited. Restoring changes nothing durable.
    pub fn restore(&mut self, thread: AgentThread) -> bool {
        if thread.ended.is_some()
            || self.knows(&thread.key)
            || !self.claim_pane(
                &thread.key,
                thread.pane,
                thread.reported_at,
                AgentThreadEndReason::Replaced,
            )
        {
            return false;
        }
        let (key, mut record) = AgentRecord::from_thread(thread);
        record.foreground_command_observed = true;
        self.agents.insert(key, record);
        true
    }

    /// Runs `change`, then marks the thread dirty when it changed durably.
    pub(super) fn tracking<T>(
        &mut self,
        key: &AgentThreadKey,
        change: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let before = self.agents.get(key).map(AgentRecord::durable);
        let result = change(self);
        if let Some(record) = self.agents.get(key)
            && before.as_ref() != Some(&record.durable())
        {
            self.dirty.insert(key.clone());
        }
        result
    }

    fn fold(&mut self, report: AgentReport, now: AgentTime) -> AgentReportOutcome {
        let AgentReport {
            thread,
            pane,
            observed_at,
            tasks,
            claude_home,
            working_directory,
            event,
        } = report;
        match event {
            AgentEvent::StatusMeasured(status_line) => {
                return self.measure_status(&thread, observed_at, status_line);
            }
            AgentEvent::SubagentStarted(id) => {
                return self.follow_subagent(&thread, |subagents| subagents.start(id, observed_at));
            }
            AgentEvent::SubagentStopped(id) => {
                return self.follow_subagent(&thread, |subagents| subagents.stop(id, observed_at));
            }
            _ => {}
        }
        // A subagent's call proves it runs, in its own order as its start does.
        let inferred = event.calling_subagent().is_some_and(|id| {
            self.agents
                .get_mut(&thread)
                .is_some_and(|record| record.subagents.start(id.clone(), observed_at))
        });
        let known = self.agents.get(&thread);
        if known.is_some_and(|record| observed_at < record.reported_at) {
            // A call's late end still retires it: parallel calls finish in any order.
            let retired = if let AgentEvent::ToolFinished {
                tool_use: Some(tool_use),
                ..
            } = &event
                && let Some(record) = self.agents.get_mut(&thread)
            {
                record.retire_call(tool_use)
            } else {
                false
            };
            return if retired || inferred {
                AgentReportOutcome::Changed
            } else {
                AgentReportOutcome::Ignored
            };
        }
        if let AgentEvent::SessionEnded(reason) = event {
            if known.is_none() {
                return AgentReportOutcome::Ignored;
            }
            self.end(
                &thread,
                AgentThreadEnd {
                    at: observed_at,
                    reason: reason.into(),
                },
            );
            return AgentReportOutcome::Changed;
        }
        if known.is_none() && !event.registers() {
            return AgentReportOutcome::Ignored;
        }
        let pane_changed = known.is_none_or(|record| record.pane != pane);
        if pane_changed && !self.claim_pane(&thread, pane, observed_at, displaced_reason(&event)) {
            return AgentReportOutcome::Ignored;
        }
        let registered = !self.agents.contains_key(&thread);
        let record = self
            .agents
            .entry(thread)
            .or_insert_with(|| AgentRecord::registered(pane, observed_at, now));
        if registered && let Some(id) = event.calling_subagent() {
            // Its subagent works for it, so it is not the idle agent a session start registers.
            record.subagents.start(id.clone(), observed_at);
            record.set_activity(AgentActivity::Working, observed_at);
        }
        record.reported_at = observed_at;
        if record.pane != pane {
            record.pane = pane;
            record.session = None;
            record.foreground_command_observed = false;
        }
        let working_directory = working_directory.or_else(|| record.working_directory.clone());
        let environment_changed = record.tasks != tasks
            || record.claude_home != claude_home
            || record.working_directory != working_directory;
        record.tasks = tasks;
        record.claude_home = claude_home;
        record.working_directory = working_directory;
        let (changed, raises_attention) = record.apply(event, observed_at);
        if raises_attention {
            AgentReportOutcome::RaisesAttention
        } else if changed || environment_changed || pane_changed || inferred {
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
        thread: &AgentThreadKey,
        at: AgentTime,
        status_line: AgentStatusLine,
    ) -> AgentReportOutcome {
        let Some(record) = self.agents.get_mut(thread) else {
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
        thread: &AgentThreadKey,
        follow: impl FnOnce(&mut AgentSubagents) -> bool,
    ) -> AgentReportOutcome {
        let Some(record) = self.agents.get_mut(thread) else {
            return AgentReportOutcome::Ignored;
        };
        if follow(&mut record.subagents) {
            AgentReportOutcome::Changed
        } else {
            AgentReportOutcome::Unchanged
        }
    }

    /// Gives `pane` to `thread`, ending for `displacing` the thread that ran there before,
    /// unless that thread reported later than `at` or the machine's agent bound leaves no room.
    fn claim_pane(
        &mut self,
        thread: &AgentThreadKey,
        pane: TerminalPaneId,
        at: AgentTime,
        displacing: AgentThreadEndReason,
    ) -> bool {
        let previous = self
            .agents
            .iter()
            .find(|(other, record)| *other != thread && record.pane == pane)
            .map(|(other, record)| (other.clone(), record.reported_at));
        match previous {
            Some((_, reported_at)) if reported_at > at => false,
            Some((previous, _)) => {
                self.end(
                    &previous,
                    AgentThreadEnd {
                        at,
                        reason: displacing,
                    },
                );
                true
            }
            None => self.agents.contains_key(thread) || self.agents.len() < AGENTS_MAX,
        }
    }

    /// Ends a live thread, which leaves the live agents and waits for the next drain.
    fn end(&mut self, thread: &AgentThreadKey, end: AgentThreadEnd) {
        let Some(mut record) = self.agents.remove(thread) else {
            return;
        };
        self.dirty.remove(thread);
        record.end(end);
        if self.ended.len() >= AGENT_ENDED_THREADS_UNDRAINED_MAX
            && let Some(earliest) = self
                .ended
                .iter()
                .min_by_key(|(_, record)| record.ended.map(|end| end.at))
                .map(|(earliest, _)| earliest.clone())
        {
            self.ended.remove(&earliest);
        }
        self.ended.insert(thread.clone(), record);
    }

    /// Names each agent's session after its pane and ends agents whose pane closed or returned
    /// to a shell, at `at`. Returns whether any agent changed.
    pub fn observe_panes(&mut self, panes: &[AgentPaneObservation], at: AgentTime) -> bool {
        let mut changed = false;
        let mut ended = Vec::new();
        for (thread, record) in &mut self.agents {
            let Some(observation) = panes.iter().find(|pane| pane.pane == record.pane) else {
                ended.push((thread.clone(), AgentThreadEndReason::PaneClosed));
                continue;
            };
            if observation.foreground != TerminalForeground::Shell {
                record.foreground_command_observed = true;
            }
            if observation.foreground == TerminalForeground::Shell
                && record.foreground_command_observed
            {
                ended.push((thread.clone(), AgentThreadEndReason::ShellReturned));
                continue;
            }
            if record.session.as_ref() != Some(&observation.session) {
                record.session = Some(observation.session.clone());
                self.dirty.insert(thread.clone());
                changed = true;
            }
        }
        for (thread, reason) in ended {
            self.end(&thread, AgentThreadEnd { at, reason });
            changed = true;
        }
        changed
    }

    /// The threads that changed durably since the last drain, ended ones included, as `owner`'s
    /// rows: what a write-behind store upserts. Context, tokens, and report times ride along with
    /// a thread's next durable change.
    pub fn take_dirty(&mut self, owner: &AgentHostName) -> Vec<AgentThread> {
        let mut threads: Vec<_> = std::mem::take(&mut self.dirty)
            .into_iter()
            .filter_map(|thread| {
                self.agents
                    .get(&thread)
                    .map(|record| record.thread(&thread, owner))
            })
            .collect();
        threads.extend(
            self.ended
                .drain()
                .map(|(thread, record)| record.thread(&thread, owner)),
        );
        threads
    }

    /// Whether no agent is live.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.agents.is_empty()
    }

    /// Whether some agent's pane awaits an inspection to name its session.
    #[must_use]
    pub fn has_unresolved_panes(&self) -> bool {
        self.agents.values().any(|record| record.session.is_none())
    }

    /// Whether the thread is live.
    #[must_use]
    pub fn contains(&self, thread: &AgentThreadKey) -> bool {
        self.agents.contains_key(thread)
    }

    /// Whether the registry holds the thread live or ended since the last drain; a report for a
    /// thread it does not know needs the thread's stored row to adopt it.
    #[must_use]
    pub fn knows(&self, thread: &AgentThreadKey) -> bool {
        self.agents.contains_key(thread) || self.ended.contains_key(thread)
    }

    /// The version the registry holds the thread at, live or ended since the last drain.
    #[must_use]
    pub fn version_of(&self, thread: &AgentThreadKey) -> Option<AgentThreadVersion> {
        self.agents
            .get(thread)
            .or_else(|| self.ended.get(thread))
            .map(AgentRecord::version)
    }

    /// Lets go of a thread whose row another host's claim took from `host`, this machine, when
    /// the claim outranks the epoch the registry holds it at, so a later report takes the thread
    /// up from its row again. Returns whether a live thread left.
    pub fn yield_to(
        &mut self,
        thread: &AgentThreadKey,
        claim: &AgentThreadOwnership,
        host: &AgentHostName,
    ) -> bool {
        let outranked = |record: &AgentRecord| {
            claim.owner != *host
                && AgentThreadOwnership {
                    owner: host.clone(),
                    epoch: record.owner_epoch,
                }
                .yields_to(claim)
        };
        if self.ended.get(thread).is_some_and(outranked) {
            self.ended.remove(thread);
        }
        if !self.agents.get(thread).is_some_and(outranked) {
            return false;
        }
        self.agents.remove(thread);
        self.dirty.remove(thread);
        true
    }

    /// The live threads in `session` that nothing runs for, with the versions the registry holds
    /// them at, which a review closing them covers even once the session's end ends them.
    #[must_use]
    pub fn idle_threads_in(
        &self,
        session: &SessionName,
    ) -> Vec<(AgentThreadKey, AgentThreadVersion)> {
        self.agents
            .iter()
            .filter(|(_, record)| {
                record.session.as_ref() == Some(session)
                    && runs_nothing(&record.activity, &record.subagents)
            })
            .map(|(thread, record)| (thread.clone(), record.version()))
            .collect()
    }

    /// The session of an agent whose pane an inspection has found.
    #[must_use]
    pub fn session_of(&self, thread: &AgentThreadKey) -> Option<&SessionName> {
        self.agents.get(thread)?.session.as_ref()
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

    /// The live agents whose sessions are known.
    #[must_use]
    pub fn statuses(&self) -> AgentStatuses {
        let agents = self
            .agents
            .iter()
            .filter_map(|(thread, record)| {
                Some(AgentStatus {
                    thread: thread.clone(),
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
                    live_subagent_types: record.subagents.live_types().cloned().collect(),
                    prompt_cache: record.status_line.prompt_cache,
                    context_tokens: record.status_line.context_tokens,
                    title: record.status_line.session_name.clone(),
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
        AgentAnswer, AgentCacheTtl, AgentContextTokens, AgentContextUse, AgentConversationId,
        AgentFailure, AgentHarness, AgentPromptCache, AgentQuestion, AgentQuestions, AgentSubagent,
        AgentSubagentId, AgentSubagentIds, AgentSubagentStop, AgentSubagentType, AgentText,
    };

    fn thread(raw: &str) -> AgentThreadKey {
        AgentThreadKey {
            harness: AgentHarness::ClaudeCode,
            conversation: AgentConversationId::try_new(raw.to_owned()).unwrap(),
        }
    }

    fn host() -> AgentHostName {
        AgentHostName::try_new("tower".to_owned()).unwrap()
    }

    fn at(micros: i64) -> AgentTime {
        AgentTime::from_unix_micros(micros)
    }

    fn started() -> AgentEvent {
        AgentEvent::SessionStarted(AgentSessionStartSource::Other)
    }

    fn ended() -> AgentEvent {
        AgentEvent::SessionEnded(AgentSessionEndReason::Other)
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
            thread: thread(raw),
            pane: TerminalPaneId::new(pane),
            observed_at: AgentTime::from_unix_micros(at),
            tasks: AgentTaskIds::default(),
            claude_home: None,
            working_directory: None,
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

    fn codex(mut report: AgentReport) -> AgentReport {
        report.thread.harness = AgentHarness::Codex;
        report
    }

    /// The ended threads a drain returns, by conversation, with their end.
    fn drained_ends(registry: &mut AgentRegistry) -> Vec<(String, AgentThreadEnd)> {
        let mut ends: Vec<_> = registry
            .take_dirty(&host())
            .into_iter()
            .filter_map(|thread| Some((thread.key.conversation.to_string(), thread.ended?)))
            .collect();
        ends.sort_by(|left, right| left.0.cmp(&right.0));
        ends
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
        registry.observe_panes(&panes, at(1000))
    }

    fn activity(registry: &AgentRegistry) -> AgentActivity {
        registry.agents[&thread("main")].activity.clone()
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
            registry.apply(report(1, started())),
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
                subagent: None,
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
                subagent: None,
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
        let agent = &registry.agents[&thread("main")];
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
                    subagent: None,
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
                    subagent: None,
                },
            )
        };
        let finished = |at, id| {
            report(
                at,
                AgentEvent::ToolFinished {
                    tool_use: tool_use(id),
                    interrupted: false,
                    subagent: None,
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
                subagent: None,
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
            registry.apply(report(7, ended())),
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
        let record = &registry.agents[&thread("main")];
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
            registry.apply(report_in("stale", 1, 4, started())),
            AgentReportOutcome::Ignored
        );
        registry.apply(report_in("new", 1, 6, started()));
        let conversations: Vec<_> = registry
            .agents
            .keys()
            .map(|thread| thread.conversation.as_ref())
            .collect();
        assert_eq!(conversations, ["new"]);
        let replaced = AgentThreadEnd {
            at: at(6),
            reason: AgentThreadEndReason::Replaced,
        };
        assert_eq!(drained_ends(&mut registry), [("old".to_owned(), replaced)]);

        // `/clear` starts the next conversation in the pane, whose start may come first.
        registry.apply(report_in(
            "cleared",
            1,
            7,
            AgentEvent::SessionStarted(AgentSessionStartSource::Clear),
        ));
        let cleared = AgentThreadEnd {
            at: at(7),
            reason: AgentThreadEndReason::Clear,
        };
        assert_eq!(drained_ends(&mut registry), [("new".to_owned(), cleared)]);
    }

    #[test]
    fn the_agent_bound_rejects_new_conversations() {
        let mut registry = AgentRegistry::default();
        for pane in 0..u32::try_from(AGENTS_MAX).unwrap() {
            let name = format!("agent-{pane}");
            registry.apply(report_in(&name, pane, 1, started()));
        }
        assert_eq!(
            registry.apply(report_in("extra", 9999, 1, started())),
            AgentReportOutcome::Ignored
        );
    }

    #[test]
    fn panes_name_sessions_and_expire_agents_that_left_them() {
        let mut registry = AgentRegistry::default();
        registry.apply(report_in("closed", 1, 1, started()));
        registry.apply(report_in("exited", 2, 1, started()));
        registry.apply(report_in("shim", 3, 1, started()));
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
        let end = |reason| AgentThreadEnd {
            at: at(1000),
            reason,
        };
        assert_eq!(
            drained_ends(&mut registry),
            [
                ("closed".to_owned(), end(AgentThreadEndReason::PaneClosed)),
                (
                    "exited".to_owned(),
                    end(AgentThreadEndReason::ShellReturned)
                ),
            ]
        );
    }

    #[test]
    fn a_shell_observed_during_startup_does_not_hide_the_agents_later_exit() {
        let mut registry = AgentRegistry::default();
        registry.apply(codex(report(1, AgentEvent::PromptSubmitted)));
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
            let codex_report = |at, event| codex(report(at, event));
            let mut registry = AgentRegistry::default();
            registry.apply(codex_report(1, AgentEvent::PromptSubmitted));
            registry.apply(codex_report(2, tool_started("call-1", "Bash", None)));
            registry.apply(codex_report(3, ending));

            assert_eq!(
                registry.apply(codex_report(4, tool_finished("call-1", None))),
                AgentReportOutcome::Unchanged
            );
            let done = status(&mut registry);
            assert_eq!(done.activity, expected);
            assert_eq!(done.step, None);
            assert_eq!(done.running_tool, None);
            assert_eq!(done.thread.harness, AgentHarness::Codex);
        }
    }

    #[test]
    fn statuses_name_linked_tasks_with_their_resolved_summaries() {
        let mut registry = AgentRegistry::default();
        let id = AgentTaskId::try_new("MUX-0290".to_owned()).unwrap();
        let mut started = report(1, started());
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

    fn tool_started(id: &str, tool: &str, by: Option<&str>) -> AgentEvent {
        AgentEvent::ToolStarted {
            step: step(tool, id),
            tool_use: tool_use(id),
            subagent: by.map(untyped),
        }
    }

    fn tool_finished(id: &str, by: Option<&str>) -> AgentEvent {
        AgentEvent::ToolFinished {
            tool_use: tool_use(id),
            interrupted: false,
            subagent: by.map(untyped),
        }
    }

    fn subagent(raw: &str) -> AgentSubagentId {
        AgentSubagentId::try_new(raw.to_owned()).unwrap()
    }

    /// A subagent whose hooks name no type.
    fn untyped(raw: &str) -> AgentSubagent {
        AgentSubagent {
            id: subagent(raw),
            agent_type: None,
        }
    }

    fn typed(raw: &str, agent_type: &str) -> AgentSubagent {
        AgentSubagent {
            id: subagent(raw),
            agent_type: AgentSubagentType::from_text(agent_type),
        }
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
        let revision = registry.agents[&thread("main")].revision();
        registry.apply(report(2, AgentEvent::AnswerStarted));
        assert!(status(&mut registry).answering);
        registry.apply(report(3, tool_started("call-1", "Read", None)));
        registry.apply(report(4, tool_started("call-2", "Bash", None)));
        let working = status(&mut registry);
        assert!(!working.answering);
        assert_eq!(working.running_tool.unwrap().as_ref(), "Bash");
        registry.apply(report(5, tool_finished("call-2", None)));
        assert_eq!(status(&mut registry).running_tool.unwrap().as_ref(), "Read");
        registry.apply(report(6, tool_finished("call-1", None)));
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
        registry.apply(report(2, tool_started("call-1", "Agent", None)));
        registry.apply(report(3, tool_started("sub-1", "Grep", Some("explorer"))));
        let delegating = status(&mut registry);
        assert_eq!(delegating.step.unwrap().tool.as_ref(), "Grep");
        assert_eq!(delegating.running_tool.unwrap().as_ref(), "Agent");
        registry.apply(report(4, tool_finished("sub-1", Some("explorer"))));
        assert_eq!(
            status(&mut registry).running_tool.unwrap().as_ref(),
            "Agent"
        );
        registry.apply(report(5, stopped()));
        assert_eq!(
            registry.apply(report(6, tool_started("sub-2", "Read", Some("explorer")))),
            AgentReportOutcome::Unchanged
        );
        assert_eq!(
            registry.apply(report(7, tool_finished("sub-2", Some("explorer")))),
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
        registry.apply(report(2, AgentEvent::SubagentStarted(untyped("a"))));
        registry.apply(report(3, AgentEvent::SubagentStarted(untyped("b"))));
        // A stop that arrives before its start keeps the subagent stopped.
        registry.apply(report(5, AgentEvent::SubagentStopped(subagent("c"))));
        registry.apply(report(4, AgentEvent::SubagentStarted(untyped("c"))));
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
        registry.apply(report(5, AgentEvent::SubagentStarted(untyped("d"))));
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
        registry.apply(codex(report(1, AgentEvent::PromptSubmitted)));
        assert_eq!(status(&mut registry).thread.harness, AgentHarness::Codex);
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
        registry.apply(report(2, tool_started("call-1", "Read", None)));
        registry.apply(report(3, tool_started("call-2", "Grep", None)));
        registry.apply(report(5, tool_finished("call-2", None)));
        assert_eq!(
            registry.apply(report(4, tool_finished("call-1", None))),
            AgentReportOutcome::Changed
        );
        assert_eq!(status(&mut registry).running_tool, None);
        assert_eq!(
            registry.apply(report(4, tool_finished("call-1", None))),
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
            registry.apply(report(3, tool_started("sub-1", "Bash", Some("explorer"))));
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
        finished.apply(report(5, tool_finished("sub-1", Some("explorer"))));
        assert_eq!(activity(&finished), answered);

        for answer in [AgentAnswer::AllowOnce, AgentAnswer::Deny] {
            let mut registry = waiting_after_turn();
            let revision = registry.agents[&thread("main")].revision();
            registry.record_answer(
                &thread("main"),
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
        registry.apply(report(1, tool_started("call-1", "Bash", None)));
        registry.apply(report(
            2,
            AgentEvent::PermissionRequested(step("Bash", "call-1")),
        ));
        registry.apply(report(3, tool_finished("call-1", None)));
        assert_eq!(activity(&registry), AgentActivity::Working);

        let mut registered = AgentRegistry::default();
        registered.apply(report(
            1,
            AgentEvent::PermissionRequested(step("Bash", "call-1")),
        ));
        registered.apply(report(2, tool_finished("call-1", None)));
        assert_eq!(activity(&registered), AgentActivity::Working);
    }

    /// A thread of `owner`'s with every durable field set, as a store holds it.
    fn stored_thread(owner: &str) -> AgentThread {
        let id = |raw: &str| subagent(raw);
        AgentThread {
            key: thread("main"),
            owner: AgentHostName::try_new(owner.to_owned()).unwrap(),
            version: AgentThreadVersion {
                owner_epoch: AgentOwnerEpoch::new(2),
                activity_revision: AgentActivityRevision::new(9),
            },
            session: SessionName::try_new("orchard".to_owned()).ok(),
            pane: TerminalPaneId::new(4),
            working_directory: AgentWorkingDirectory::try_new("/work/orchard".to_owned()).ok(),
            claude_home: ClaudeHome::try_new("/home/ana/.claude-work".to_owned()).ok(),
            title: Some(text("Plan the raised bed")),
            tasks: AgentTaskIds::try_new(vec![AgentTaskId::try_new("MUX-1".to_owned()).unwrap()])
                .unwrap(),
            activity: AgentActivity::Errored(AgentFailure {
                kind: text("overloaded"),
                message: Some(text("API Error: 529")),
            }),
            turn_started_at: Some(at(3)),
            activity_changed_at: at(5),
            reported_at: at(6),
            context: AgentContextUse::try_new(40).ok(),
            context_tokens: Some(AgentContextTokens::new(150_000)),
            subagents: AgentSubagents::new(
                [typed("survey", "Explore")],
                [AgentSubagentStop {
                    id: id("lint"),
                    at: at(5),
                }],
                Some(at(4)),
            ),
            first_seen_at: at(1),
            ended: None,
        }
    }

    #[test]
    fn a_thread_restores_into_a_record_that_projects_every_durable_field_back() {
        let live = stored_thread("tower");
        let (key, record) = AgentRecord::from_thread(live.clone());
        assert_eq!(record.thread(&key, &host()), live);

        let ended = AgentThread {
            subagents: AgentSubagents::default(),
            ended: Some(AgentThreadEnd {
                at: at(7),
                reason: AgentThreadEndReason::ProcessGone,
            }),
            ..live
        };
        let (key, record) = AgentRecord::from_thread(ended.clone());
        assert_eq!(record.thread(&key, &host()), ended);
    }

    #[test]
    fn a_restored_thread_shows_as_it_was_and_drains_only_once_it_changes() {
        let mut registry = AgentRegistry::default();
        let mut ended = stored_thread("tower");
        ended.ended = Some(AgentThreadEnd {
            at: at(7),
            reason: AgentThreadEndReason::SessionEnd,
        });
        assert!(!registry.restore(ended));
        assert!(registry.restore(stored_thread("tower")));
        assert!(!registry.restore(stored_thread("tower")));
        assert_eq!(registry.take_dirty(&host()), []);

        let restored = registry.statuses().into_vec().remove(0);
        assert_eq!(restored.activity_revision, AgentActivityRevision::new(9));
        assert_eq!(restored.live_subagents, 1);
        assert_eq!(restored.title, Some(text("Plan the raised bed")));

        registry.apply(report_in("main", 4, 8, AgentEvent::PromptSubmitted));
        let drained = registry.take_dirty(&host());
        assert_eq!(drained.len(), 1);
        assert_eq!(
            drained[0].version,
            AgentThreadVersion {
                owner_epoch: AgentOwnerEpoch::new(2),
                activity_revision: AgentActivityRevision::new(10),
            }
        );
        assert_eq!(drained[0].first_seen_at, at(1));
    }

    #[test]
    fn a_restored_thread_ends_once_its_pane_shows_a_shell() {
        let mut registry = AgentRegistry::default();
        assert!(registry.restore(stored_thread("tower")));
        assert!(observe(&mut registry, &[(4, "orchard", "zsh")]));
        assert!(registry.is_empty());
        assert_eq!(
            drained_ends(&mut registry),
            [(
                "main".to_owned(),
                AgentThreadEnd {
                    at: at(1000),
                    reason: AgentThreadEndReason::ShellReturned,
                }
            )]
        );
    }

    #[test]
    fn subagent_hooks_keep_a_restored_thread_delegating_until_they_stop() {
        let mut registry = AgentRegistry::default();
        registry.restore(AgentThread {
            activity: AgentActivity::Done(Some(AgentTurnEnding::Answered)),
            ..stored_thread("tower")
        });
        let in_pane = |at, event| report_in("main", 4, at, event);
        // An unknown subagent's call, older than the thread's last report, still proves it runs.
        assert_eq!(
            registry.apply(in_pane(5, tool_finished("call-9", Some("review")))),
            AgentReportOutcome::Changed
        );
        let delegating = registry.statuses().into_vec().remove(0);
        assert!(delegating.is_delegating());
        assert_eq!(delegating.live_subagents, 2);
        // A stopped subagent's late call, observed before its stop, does not count it again.
        registry.apply(in_pane(4, tool_started("call-8", "Read", Some("lint"))));
        assert_eq!(registry.statuses().as_slice()[0].live_subagents, 2);

        registry.apply(in_pane(10, AgentEvent::SubagentStopped(subagent("survey"))));
        registry.apply(in_pane(11, AgentEvent::SubagentStopped(subagent("review"))));
        let done = registry.statuses().into_vec().remove(0);
        assert!(!done.is_delegating());
        assert_eq!(
            done.activity,
            AgentActivity::Done(Some(AgentTurnEnding::Answered))
        );
    }

    #[test]
    fn a_subagent_resumed_after_its_stop_counts_again_from_its_hooks() {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        registry.apply(report(2, AgentEvent::SubagentStarted(untyped("a"))));
        registry.apply(report(5, AgentEvent::SubagentStopped(subagent("a"))));
        // A call observed before the stop is late, not a resumed run.
        registry.apply(report(4, tool_started("call-1", "Read", Some("a"))));
        assert_eq!(status(&mut registry).live_subagents, 0);
        registry.apply(report(
            6,
            AgentEvent::TurnStopped {
                background_subagents: Some(AgentSubagentIds::default()),
            },
        ));
        assert_eq!(
            registry.apply(report(7, tool_started("call-2", "Read", Some("a")))),
            AgentReportOutcome::Changed
        );
        let delegating = status(&mut registry);
        assert!(delegating.is_delegating());
        assert_eq!(delegating.live_subagents, 1);
        registry.apply(report(8, AgentEvent::SubagentStopped(subagent("a"))));
        assert_eq!(status(&mut registry).live_subagents, 0);
    }

    #[test]
    fn a_turn_that_lists_a_resumed_subagent_has_not_finished() {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        registry.apply(report(2, AgentEvent::SubagentStarted(untyped("a"))));
        registry.apply(report(5, AgentEvent::SubagentStopped(subagent("a"))));
        assert_eq!(
            registry.apply(report(
                6,
                AgentEvent::TurnStopped {
                    background_subagents: Some(AgentSubagentIds::from_ids([subagent("a")])),
                },
            )),
            AgentReportOutcome::Changed
        );
        assert_eq!(status(&mut registry).live_subagents, 1);
    }

    #[test]
    fn a_thread_a_subagents_hook_registers_works_while_that_subagent_runs() {
        let mut registry = AgentRegistry::default();
        assert_eq!(
            registry.apply(report(1, tool_finished("call-1", Some("survey")))),
            AgentReportOutcome::Changed
        );
        registry.apply(report(2, tool_started("call-2", "Grep", Some("lint"))));
        let working = status(&mut registry);
        assert_eq!(working.activity, AgentActivity::Working);
        assert_eq!(working.live_subagents, 2);
        assert_eq!(working.step.unwrap().tool.as_ref(), "Grep");

        registry.apply(report(3, AgentEvent::SubagentStopped(subagent("survey"))));
        registry.apply(report(4, AgentEvent::SubagentStopped(subagent("lint"))));
        assert_eq!(
            registry.apply(report(5, stopped())),
            AgentReportOutcome::RaisesAttention
        );
    }

    #[test]
    fn a_turns_list_covers_older_subagent_calls_and_the_bound_caps_inferred_ones() {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        registry.apply(report(
            10,
            AgentEvent::TurnStopped {
                background_subagents: Some(AgentSubagentIds::default()),
            },
        ));
        assert_eq!(
            registry.apply(report(9, tool_finished("call-1", Some("survey")))),
            AgentReportOutcome::Ignored
        );
        for index in 0..=crate::agents::AGENT_SUBAGENTS_MAX {
            let name = format!("helper-{index}");
            registry.apply(report(11, tool_finished("call-2", Some(&name))));
        }
        assert_eq!(
            status(&mut registry).live_subagents,
            u32::try_from(crate::agents::AGENT_SUBAGENTS_MAX).unwrap()
        );
    }

    #[test]
    fn only_durable_transitions_dirty_a_thread_and_measurements_ride_along() {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        assert_eq!(registry.take_dirty(&host()).len(), 1);

        registry.apply(report(2, tool_started("call-1", "Bash", None)));
        registry.apply(report(3, AgentEvent::AnswerStarted));
        registry.apply(report(4, tool_finished("call-1", None)));
        registry.apply(report(
            5,
            AgentEvent::StatusMeasured(AgentStatusLine {
                context: AgentContextUse::try_new(40).ok(),
                context_tokens: Some(AgentContextTokens::new(150_000)),
                prompt_cache: Some(AgentPromptCache {
                    ttl: AgentCacheTtl::FiveMinutes,
                    expires_at: at(300),
                }),
                session_name: None,
            }),
        ));
        assert_eq!(registry.take_dirty(&host()), []);

        let durable = [
            AgentEvent::StatusMeasured(AgentStatusLine {
                session_name: Some(text("orchard")),
                ..AgentStatusLine::default()
            }),
            AgentEvent::SubagentStarted(untyped("survey")),
            AgentEvent::PermissionRequested(step("Bash", "rm")),
        ];
        for (at, event) in (6..).zip(durable) {
            registry.apply(report(at, event.clone()));
            let drained = registry.take_dirty(&host());
            assert_eq!(drained.len(), 1, "{event:?}");
            assert_eq!(drained[0].context, AgentContextUse::try_new(40).ok());
        }
        let revision = registry.agents[&thread("main")].revision();
        registry.record_answer(&thread("main"), revision, &AgentAnswer::AllowOnce, at(9));
        assert_eq!(registry.take_dirty(&host()).len(), 1);
        observe(&mut registry, &[(1, "orchard", "claude")]);
        assert_eq!(
            registry.take_dirty(&host())[0]
                .session
                .as_ref()
                .unwrap()
                .as_ref(),
            "orchard"
        );
        observe(&mut registry, &[(1, "orchard", "claude")]);
        assert_eq!(registry.take_dirty(&host()), []);
    }

    #[test]
    fn a_session_end_ends_the_thread_for_the_drain_instead_of_forgetting_it() {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        registry.apply(report(2, AgentEvent::SubagentStarted(untyped("survey"))));
        assert_eq!(
            registry.apply(report(
                3,
                AgentEvent::SessionEnded(AgentSessionEndReason::Clear)
            )),
            AgentReportOutcome::Changed
        );
        assert!(registry.is_empty());
        assert_eq!(registry.statuses().as_slice(), []);
        assert!(!registry.contains(&thread("main")));
        assert!(registry.knows(&thread("main")));
        // Nothing but activity after its end takes it up again.
        assert_eq!(
            registry.apply(report(2, AgentEvent::PromptSubmitted)),
            AgentReportOutcome::Ignored
        );
        assert_eq!(
            registry.apply(report(4, AgentEvent::Idle)),
            AgentReportOutcome::Ignored
        );

        let drained = registry.take_dirty(&host());
        assert_eq!(drained.len(), 1);
        assert_eq!(
            drained[0].ended,
            Some(AgentThreadEnd {
                at: at(3),
                reason: AgentThreadEndReason::Clear,
            })
        );
        assert_eq!(drained[0].subagents.live(), []);
        assert!(!registry.knows(&thread("main")));
    }

    #[test]
    fn a_registration_and_a_revival_mint_epochs_no_lower_than_the_second_they_happen_in() {
        let second = |seconds: i64| at(seconds * 1_000_000);
        let mut registry = AgentRegistry::default();
        let now = second(1_700_000_000);
        registry.apply_adopting(report(1, started()), AgentThreadAdoption::Fresh, now);
        let registered = registry.take_dirty(&host()).remove(0).version.owner_epoch;
        assert_eq!(registered, AgentOwnerEpoch::new(1_700_000_000));

        registry.apply(report(2, ended()));
        registry.apply_adopting(
            report(3, started()),
            AgentThreadAdoption::Fresh,
            second(1_600_000_000),
        );
        let revived = registry.take_dirty(&host()).remove(0).version.owner_epoch;
        assert_eq!(revived, AgentOwnerEpoch::new(1_700_000_001));
    }

    #[test]
    fn activity_after_an_undrained_end_revives_the_thread_one_epoch_on() {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        registry.apply(report(2, ended()));
        assert_eq!(
            registry.apply(report_in("main", 3, 4, started())),
            AgentReportOutcome::Changed
        );
        let drained = registry.take_dirty(&host());
        assert_eq!(drained.len(), 1);
        assert_eq!(drained[0].ended, None);
        assert_eq!(drained[0].version.owner_epoch, AgentOwnerEpoch::new(2));
        assert_eq!(drained[0].pane, TerminalPaneId::new(3));
        assert_eq!(drained[0].first_seen_at, at(1));
    }

    #[test]
    fn a_claimed_row_is_held_at_the_reports_pane_and_takes_its_non_registering_hooks() {
        let mut registry = AgentRegistry::default();
        let prompt = report_in("main", 1, 20, AgentEvent::PromptSubmitted);
        let adoption =
            AgentThreadAdoption::decide(Some(stored_thread("gus")), &host(), &prompt, at(20));
        assert_eq!(
            registry.apply_adopting(prompt, adoption, at(20)),
            AgentReportOutcome::Changed
        );
        let drained = registry.take_dirty(&host());
        assert_eq!(drained[0].owner, host());
        assert_eq!(drained[0].version.owner_epoch, AgentOwnerEpoch::new(3));
        assert_eq!(drained[0].pane, TerminalPaneId::new(1));
        assert_eq!(drained[0].session, None);

        let mut restored = AgentRegistry::default();
        let stop = report_in(
            "main",
            4,
            7,
            AgentEvent::SubagentStopped(subagent("survey")),
        );
        let adoption =
            AgentThreadAdoption::decide(Some(stored_thread("tower")), &host(), &stop, at(7));
        assert_eq!(
            restored.apply_adopting(stop, adoption, at(7)),
            AgentReportOutcome::Changed
        );
        assert_eq!(restored.take_dirty(&host())[0].subagents.live(), []);
        // A thread the registry holds takes its reports whatever a stale row decided.
        assert_ne!(
            restored.apply_adopting(
                report_in("main", 4, 8, AgentEvent::Idle),
                AgentThreadAdoption::Refused,
                at(8),
            ),
            AgentReportOutcome::Ignored
        );
        assert_eq!(
            AgentRegistry::default().apply_adopting(
                report(30, started()),
                AgentThreadAdoption::Refused,
                at(30)
            ),
            AgentReportOutcome::Ignored
        );
    }

    #[test]
    fn a_thread_leaves_only_for_another_hosts_claim_that_outranks_its_epoch() {
        let mut registry = AgentRegistry::default();
        assert!(registry.restore(stored_thread("tower")));
        let gus = AgentHostName::try_new("gus".to_owned()).unwrap();
        let claim = |owner: &AgentHostName, epoch| AgentThreadOwnership {
            owner: owner.clone(),
            epoch: AgentOwnerEpoch::new(epoch),
        };
        // At the held epoch the higher host name keeps it, and this host's own row never claims
        // it away.
        assert!(!registry.yield_to(&thread("main"), &claim(&gus, 2), &host()));
        assert!(!registry.yield_to(&thread("main"), &claim(&host(), 9), &host()));
        assert_eq!(
            registry.version_of(&thread("main")).map(|v| v.owner_epoch),
            Some(AgentOwnerEpoch::new(2))
        );

        assert!(registry.yield_to(&thread("main"), &claim(&gus, 3), &host()));
        assert!(!registry.knows(&thread("main")));
        assert_eq!(registry.version_of(&thread("main")), None);
        assert_eq!(registry.take_dirty(&host()), []);
    }

    #[test]
    fn ended_threads_free_their_place_under_the_live_bound() {
        let mut registry = AgentRegistry::default();
        for pane in 0..u32::try_from(AGENTS_MAX).unwrap() {
            let name = format!("agent-{pane}");
            registry.apply(report_in(&name, pane, 1, started()));
        }
        registry.apply(report_in("agent-0", 0, 2, ended()));
        assert_eq!(
            registry.apply(report_in("extra", 9999, 3, started())),
            AgentReportOutcome::Changed
        );
    }
}
