//! Folds agent reports into each agent's activity, and tracks which threads changed durably
//! since a write-behind store last drained them.

use std::collections::{BTreeSet, HashMap, HashSet};

pub use continues::{AGENT_TURN_CONTINUES_MAX, AgentContinue};
pub use reconciliation::{AgentProcessLiveness, ClaudeLiveSession, ClaudeSessionStatus};

use super::{
    AGENTS_MAX, AgentActivity, AgentActivityRevision, AgentDialogScreen, AgentEvent, AgentHarness,
    AgentHostName, AgentOwnerEpoch, AgentPending, AgentQuestions, AgentReport,
    AgentSessionEndReason, AgentSessionStartSource, AgentStatus, AgentStatusLine, AgentStatuses,
    AgentStep, AgentSubagents, AgentTask, AgentTaskId, AgentTaskIds, AgentTaskSummary, AgentThread,
    AgentThreadAdoption, AgentThreadEnd, AgentThreadEndReason, AgentThreadKey,
    AgentThreadOwnership, AgentThreadVersion, AgentTime, AgentToolName, AgentToolUseId,
    AgentTurnEnding, AgentTurnQuestions, AgentTypedAnswer, AgentWorkingDirectory, ClaudeHome,
    thread::runs_nothing,
};
use crate::{
    SessionName,
    terminal_activity::{TerminalForeground, TerminalPaneId},
};

mod continues;
mod dialog_queue;
mod permissions;
mod reconciliation;
mod silence;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentReportOutcome {
    /// Older than the agent's newest report, from an unknown agent the event cannot register, or
    /// beyond the machine's agent bound.
    Ignored,
    Unchanged,
    Changed,
    /// The agent started waiting on its owner, its turn failed with no continue left to retry it,
    /// or it finished a turn with no subagent left working for it.
    RaisesAttention,
}

impl AgentReportOutcome {
    #[must_use]
    pub const fn changed(self) -> bool {
        matches!(self, Self::Changed | Self::RaisesAttention)
    }
}

/// One local multiplexer pane, as an inspection found it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentPaneObservation {
    pub pane: TerminalPaneId,
    pub session: SessionName,
    pub foreground: TerminalForeground,
    pub codex_action_required: bool,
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
    /// Codex can keep running tools while its terminal asks for input. Keep the hook
    /// activity underneath so a title change reveals the latest state.
    codex_input: Option<super::AgentText>,
    revision: AgentActivityRevision,
    owner_epoch: AgentOwnerEpoch,
    /// The call a pending request waits on, whose end answers it.
    awaited_tool_use: Option<AgentToolUseId>,
    /// An answer typed into the dialog of the activity at `revision`.
    typed_answer: Option<AgentTypedAnswer>,
    /// What a done or failed agent returns to once a background subagent's request is answered.
    idle_before_wait: Option<AgentActivity>,
    permissions: permissions::AgentPermissionCalls,
    step: Option<AgentStep>,
    /// The main thread's calls that have not finished, oldest first.
    running_tools: Vec<(AgentToolUseId, AgentToolName)>,
    /// The main thread's question calls, which permission requests and late reports pair with,
    /// and the permission requests queued behind them.
    dialogs: dialog_queue::AgentDialogQueue,
    /// The last turn end, which closed the requests made through that time.
    turn_ended_at: Option<AgentTime>,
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
    continues: continues::AgentTurnContinues,
    silence: silence::AgentSilence,
    /// What the final message of the turn that ended at the revision asks, held in memory only.
    turn_questions: Option<(AgentActivityRevision, AgentTurnQuestions)>,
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
    typed_answer: Option<AgentTypedAnswer>,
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
            codex_input: None,
            revision: AgentActivityRevision::default(),
            owner_epoch: AgentOwnerEpoch::default(),
            awaited_tool_use: None,
            typed_answer: None,
            idle_before_wait: None,
            permissions: permissions::AgentPermissionCalls::default(),
            step: None,
            running_tools: Vec::new(),
            dialogs: dialog_queue::AgentDialogQueue::default(),
            turn_ended_at: None,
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
            continues: continues::AgentTurnContinues::default(),
            silence: silence::AgentSilence::new(at),
            turn_questions: None,
        }
    }

    /// A thread this host registers at `now` with no row of it held, from a report or a
    /// session it recovers, at the first epoch it mints.
    fn registered(pane: TerminalPaneId, at: AgentTime, now: AgentTime) -> Self {
        Self {
            owner_epoch: AgentOwnerEpoch::default().after(now),
            silence: silence::AgentSilence::new(now),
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
            typed_answer,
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
            turn_ended_at: matches!(
                activity,
                AgentActivity::Done(Some(_)) | AgentActivity::Errored(_)
            )
            .then_some(activity_changed_at),
            typed_answer: typed_answer.filter(|_| matches!(activity, AgentActivity::Waiting(_))),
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
            typed_answer: self.typed_answer,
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
            typed_answer: self.typed_answer,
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

    const fn finished_answering(&self) -> bool {
        matches!(
            self.activity,
            AgentActivity::Done(Some(AgentTurnEnding::Answered))
        )
    }

    /// The questions detected for the turn the agent still rests at the end of.
    fn current_turn_questions(&self) -> Option<&AgentTurnQuestions> {
        self.turn_questions
            .as_ref()
            .filter(|(revision, _)| *revision == self.revision && self.finished_answering())
            .map(|(_, questions)| questions)
    }

    fn observe_codex_input(&mut self, requested: bool, at: AgentTime) -> bool {
        if requested == self.codex_input.is_some() {
            return false;
        }
        self.codex_input = if requested {
            super::AgentText::from_text("Action required")
        } else {
            None
        };
        if self.activity.needs_owner() {
            return false;
        }
        self.renew_revision(at);
        true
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
        self.renew_revision(at);
        (true, needs_owner)
    }

    /// Starts a new revision of the activity at `at`, which no answer has been typed into yet.
    fn renew_revision(&mut self, at: AgentTime) {
        self.typed_answer = None;
        self.revision = self.revision.next();
        self.activity_changed_at = at;
        self.continues.settle();
    }

    pub(super) fn end_turn(&mut self, activity: AgentActivity, at: AgentTime) -> (bool, bool) {
        let at = at.max(self.activity_changed_at);
        self.turn_ended_at = Some(at);
        let step_changed = self.step.take().is_some();
        let calls_changed = self.stop_calls();
        let (changed, needs_owner) = self.set_activity(activity, at);
        (changed || step_changed || calls_changed, needs_owner)
    }

    /// Forgets running calls and answering, which a turn's end or a new prompt leaves behind.
    fn stop_calls(&mut self) -> bool {
        let changed = !self.running_tools.is_empty() || self.answering;
        self.running_tools.clear();
        self.dialogs.stop();
        self.permissions = permissions::AgentPermissionCalls::default();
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

    /// Waits on `questions`: its call's, or a permission request's, which names no call and waits
    /// on the call that asks them.
    fn ask(
        &mut self,
        questions: AgentQuestions,
        tool_use: Option<AgentToolUseId>,
        at: AgentTime,
    ) -> (bool, bool) {
        match tool_use {
            Some(call) => {
                if !self.dialogs.ask(call, questions, at) {
                    return (false, false);
                }
            }
            None if !self.dialogs.has_questions() && !self.waits_on_permission() => {
                return self.wait(AgentPending::Questions(questions), None, at);
            }
            // Its call's start is on its way, or its dialog queues behind the one shown.
            None => {}
        }
        if self.waits_on_permission() {
            return (false, false);
        }
        self.wait_on_shown_questions(at)
    }

    /// Waits on questions reported after a later report while their call is open, unless they
    /// were asked before the turn started or ended, either of which closed their dialogs.
    fn ask_late(
        &mut self,
        questions: AgentQuestions,
        tool_use: Option<AgentToolUseId>,
        at: AgentTime,
    ) -> (bool, bool) {
        let open = match tool_use {
            Some(call) => self.dialogs.ask(call, questions, at),
            None => self.dialogs.asks(&questions),
        };
        if !open || self.waits_on_permission() {
            return (false, false);
        }
        self.wait_on_shown_questions(at.max(self.activity_changed_at))
    }

    /// Waits on the dialog Claude Code shows when it is the oldest open question call's. Another
    /// call asking the same questions opens a new dialog, which an answer typed into the last one
    /// does not answer.
    fn wait_on_shown_questions(&mut self, at: AgentTime) -> (bool, bool) {
        let Some(dialog_queue::AgentQueuedDialog::Questions { call, questions }) =
            self.dialogs.front().cloned()
        else {
            return (false, false);
        };
        if !self.waits_on(&questions) {
            return self.wait(AgentPending::Questions(questions), Some(call), at);
        }
        match self.awaited_tool_use.replace(call.clone()) {
            Some(awaited) if awaited != call => {
                self.renew_revision(at);
                (true, true)
            }
            _ => (false, false),
        }
    }

    /// Whether a permission request waits, which questions asked after it queue behind, as
    /// Claude Code shows its requests in the order they came.
    const fn waits_on_permission(&self) -> bool {
        matches!(
            self.activity,
            AgentActivity::Waiting(AgentPending::Permission(_))
        )
    }

    fn waits_on(&self, questions: &AgentQuestions) -> bool {
        matches!(
            &self.activity,
            AgentActivity::Waiting(AgentPending::Questions(asked)) if asked == questions
        )
    }

    /// Leaves an answered request for the next dialog Claude Code shows, or else for the
    /// activity the request interrupted.
    pub(super) fn leave_wait(&mut self, at: AgentTime) -> (bool, bool) {
        if self.waits_on_permission() {
            self.permissions.answer(at);
        }
        if let Some((step, call)) = self.dialogs.take_front_permission() {
            return self.wait_on_next(AgentPending::Permission(step), call, at);
        }
        if self.dialogs.front().is_some() {
            return self.wait_on_shown_questions(at);
        }
        let resumed = self.resumed_activity();
        self.set_activity(resumed, at)
    }

    /// Waits on a dialog Claude Code shows after another, at a new revision even when it asks
    /// the same.
    fn wait_on_next(
        &mut self,
        pending: AgentPending,
        awaited: Option<AgentToolUseId>,
        at: AgentTime,
    ) -> (bool, bool) {
        if !matches!(&self.activity, AgentActivity::Waiting(waited) if *waited == pending) {
            return self.wait(pending, awaited, at);
        }
        self.awaited_tool_use = awaited;
        self.renew_revision(at);
        (true, true)
    }

    /// Waits on the request `screen` shows when the agent queued it, since Claude Code shows it
    /// before the one the agent waits on. Returns whether it did.
    pub(super) fn wait_on_screen(&mut self, screen: &AgentDialogScreen, at: AgentTime) -> bool {
        if let Some((call, questions)) = self.dialogs.bring_forward_shown_on(screen) {
            if let AgentActivity::Waiting(AgentPending::Permission(step)) = &self.activity {
                self.dialogs
                    .queue_permission_next(step.clone(), self.awaited_tool_use.clone());
            }
            return self
                .wait_on_next(AgentPending::Questions(questions), Some(call), at)
                .0;
        }
        if screen.shows_permission_dialog()
            && let Some((step, call)) = self.dialogs.take_permission()
        {
            return self
                .wait_on_next(AgentPending::Permission(step), call, at)
                .0;
        }
        false
    }

    /// Waits on a permission request, or queues it behind the question dialogs Claude Code
    /// shows first, as it shows its requests in the order they came.
    fn request_permission(&mut self, step: AgentStep, at: AgentTime) -> (bool, bool) {
        if self.turn_ended_at.is_some_and(|ended| at <= ended)
            || (self.waits_on_permission() && at <= self.activity_changed_at)
        {
            return (false, false);
        }
        let permissions::PermissionMatch::Open(awaited) =
            self.permissions.permission_for(&step.tool, at)
        else {
            return (false, false);
        };
        let behind_questions = matches!(
            self.activity,
            AgentActivity::Waiting(AgentPending::Questions(_))
        ) || self.dialogs.has_questions();
        if behind_questions {
            self.dialogs.queue_permission(step, awaited, at);
            return (false, false);
        }
        self.wait(
            AgentPending::Permission(step),
            awaited,
            at.max(self.activity_changed_at),
        )
    }

    /// A parallel call can report ahead of the dialog or turn end. Keep the newer
    /// report's pane, environment and timestamp while applying the event to its turn.
    fn apply_late(
        &mut self,
        event: AgentEvent,
        at: AgentTime,
        harness: AgentHarness,
    ) -> (bool, bool) {
        if self.turn_started_at.is_some_and(|started| at < started)
            || self.turn_ended_at.is_some_and(|ended| at <= ended)
        {
            return (false, false);
        }
        match event {
            AgentEvent::TurnStopped { .. }
            | AgentEvent::TurnFailed(_)
            | AgentEvent::Idle
            | AgentEvent::ToolFinished { .. }
            | AgentEvent::PermissionRequested(_) => self.apply_with_continues(event, at, harness),
            AgentEvent::QuestionsAsked {
                questions,
                tool_use,
            } => self.ask_late(questions, tool_use, at),
            _ => (false, false),
        }
    }

    pub(super) const fn typed_answer(&self) -> Option<AgentTypedAnswer> {
        self.typed_answer
    }

    /// Notes an answer typed into the dialog the agent waits on. Returns whether none was before.
    pub(super) fn type_answer(&mut self, at: AgentTime) -> bool {
        let first = self.typed_answer.is_none();
        if matches!(self.activity, AgentActivity::Waiting(_)) && first {
            self.typed_answer = Some(AgentTypedAnswer::new(at));
            return true;
        }
        false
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
            self.permissions.start(&step.tool, tool_use, at);
        }
        if by_subagent && self.is_idle() {
            return (false, false);
        }
        let shown = step.replaces(self.step.as_ref());
        let step_changed = shown && self.step.as_ref() != Some(&step);
        let calls_changed = !by_subagent && self.run_call(tool_use, &step.tool);
        if shown {
            self.step = Some(step);
        }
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
        self.permissions.finish(tool_use, at);
        if let Some(tool_use) = tool_use {
            if !by_subagent {
                self.dialogs.finish(tool_use, at);
            }
            self.dialogs.finish_permissions(tool_use, at);
        }
        if matches!(
            self.activity,
            AgentActivity::Done(Some(_)) | AgentActivity::Errored(_)
        ) {
            return (false, false);
        }
        if interrupted && !by_subagent {
            return self.end_turn(AgentActivity::Done(Some(AgentTurnEnding::Aborted)), at);
        }
        let calls_changed = tool_use.is_some_and(|tool_use| self.retire_call(tool_use));
        let late = at < self.reported_at;
        let (changed, needs_owner) = if let AgentActivity::Waiting(pending) = &self.activity {
            let matches_call = self
                .awaited_tool_use
                .as_ref()
                .map(|awaited| tool_use == Some(awaited));
            let answers = match pending {
                // A running main-thread call or a subagent's call cannot be the question's.
                AgentPending::Questions(_) => {
                    (!late || tool_use.is_some())
                        && matches_call.unwrap_or(!(by_subagent || calls_changed))
                }
                // The call is inferred. An end stamped before the request cannot answer it.
                AgentPending::Permission(_) => {
                    at >= self.activity_changed_at && matches_call.unwrap_or(true)
                }
                AgentPending::Input(_) => !late,
            };
            if !answers {
                return (calls_changed, false);
            }
            self.leave_wait(at.max(self.activity_changed_at))
        } else if late || (by_subagent && self.is_idle()) {
            return (calls_changed, false);
        } else {
            self.set_activity(AgentActivity::Working, at)
        };
        (changed || calls_changed, needs_owner)
    }

    fn start_turn(&mut self, at: AgentTime) -> (bool, bool) {
        let restarted = self.turn_started_at != Some(at) || self.step.is_some();
        self.turn_started_at = Some(at);
        self.turn_ended_at = None;
        self.step = None;
        let calls_changed = self.stop_calls();
        let (changed, needs_owner) = self.set_activity(AgentActivity::Working, at);
        (changed || restarted || calls_changed, needs_owner)
    }

    fn apply_with_continues(
        &mut self,
        event: AgentEvent,
        at: AgentTime,
        harness: AgentHarness,
    ) -> (bool, bool) {
        let turn_move = continues::AgentTurnMove::from_event(&event);
        let (changed, raises_attention) = self.apply(event, at);
        let continuing =
            turn_move.is_some_and(|turn_move| self.follow_continues(turn_move, harness, at));
        (changed, raises_attention && !continuing)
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
            // Output delivered mid-turn continues that turn.
            AgentEvent::CodeOutputDelivered if !self.is_idle() => (false, false),
            AgentEvent::PromptSubmitted | AgentEvent::CodeOutputDelivered => self.start_turn(at),
            AgentEvent::ToolStarted {
                step,
                tool_use,
                subagent,
            } => self.start_call(step, tool_use, subagent.is_some(), at),
            AgentEvent::PermissionRequested(step) => self.request_permission(step, at),
            AgentEvent::QuestionsAsked {
                questions,
                tool_use,
            } => self.ask(questions, tool_use, at),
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
                message: _,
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
    /// Applies a report, minting the epochs it takes threads up at, and hearing the agent, as of
    /// its own time. A thread that ended here since the last drain revives on activity after its
    /// end; any other thread the registry does not hold registers as new when its event can.
    pub fn apply(&mut self, report: AgentReport) -> AgentReportOutcome {
        let now = report.observed_at;
        self.apply_adopting(report, AgentThreadAdoption::Fresh, now)
    }

    /// Applies a report for a thread the registry may not hold, taking it up as `adoption`
    /// decided from the thread's stored row. A thread that ended here since the last drain
    /// revives from what the registry holds instead, which is newer than its row. A thread it
    /// registers or revives takes the epoch this host mints at `now`, when this host hears the
    /// agent.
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
            record.codex_input = None;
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
        let heard = self
            .agents
            .get_mut(&report.thread)
            .is_some_and(|record| record.hear(&report.event, now));
        let outcome = self.fold_event(report, now);
        if heard && !outcome.changed() {
            AgentReportOutcome::Changed
        } else {
            outcome
        }
    }

    fn fold_event(&mut self, report: AgentReport, now: AgentTime) -> AgentReportOutcome {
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
            let (changed, raises_attention) = self
                .agents
                .get_mut(&thread)
                .map_or((false, false), |record| {
                    record.apply_late(event, observed_at, thread.harness)
                });
            return if raises_attention {
                AgentReportOutcome::RaisesAttention
            } else if changed || inferred {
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
        let harness = thread.harness;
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
            record.codex_input = None;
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
        let (changed, raises_attention) = record.apply_with_continues(event, observed_at, harness);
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
        self.observe_panes_with_attention(panes, at, |_| {})
    }

    /// Reports a newly visible Codex input request once, even while the title flashes.
    pub fn observe_panes_with_attention(
        &mut self,
        panes: &[AgentPaneObservation],
        at: AgentTime,
        mut attention: impl FnMut(&AgentThreadKey),
    ) -> bool {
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
            let requested =
                thread.harness == AgentHarness::Codex && observation.codex_action_required;
            let input_changed = record.observe_codex_input(requested, at);
            if input_changed && requested {
                attention(thread);
            }
            if input_changed || record.session.as_ref() != Some(&observation.session) {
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

    /// The activity revision at which `thread` rests after finishing its turn's answer, which a
    /// detection of the questions in that turn's final message names.
    #[must_use]
    pub fn answered_turn(&self, thread: &AgentThreadKey) -> Option<AgentActivityRevision> {
        let record = self.agents.get(thread)?;
        record.finished_answering().then_some(record.revision)
    }

    /// Records the questions detected in the final message of `thread`'s turn that ended at
    /// `revision`, unless the agent moved on since. Returns whether clients' view changed.
    pub fn set_turn_questions(
        &mut self,
        thread: &AgentThreadKey,
        revision: AgentActivityRevision,
        questions: AgentTurnQuestions,
    ) -> bool {
        let Some(record) = self.agents.get_mut(thread) else {
            return false;
        };
        if record.revision != revision || !record.finished_answering() {
            return false;
        }
        let changed = record.current_turn_questions() != Some(&questions);
        record.turn_questions = Some((revision, questions));
        changed
    }

    /// The live agents whose sessions are known.
    #[must_use]
    pub fn statuses(&self) -> AgentStatuses {
        let agents = self
            .agents
            .iter()
            .filter_map(|(thread, record)| {
                let input = record
                    .codex_input
                    .as_ref()
                    .filter(|_| !record.activity.needs_owner());
                Some(AgentStatus {
                    thread: thread.clone(),
                    session: record.session.clone()?,
                    pane: record.pane,
                    activity: input.map_or_else(
                        || record.activity.clone(),
                        |message| AgentActivity::Waiting(AgentPending::Input(message.clone())),
                    ),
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
                    silent_since: record.silence.since().filter(|_| input.is_none()),
                    typed_answer: record.typed_answer,
                    retrying: record.continues.is_retrying(),
                    turn_questions: record.current_turn_questions().cloned(),
                })
            })
            .collect();
        AgentStatuses::sorted(agents)
    }
}

#[cfg(test)]
mod tests;
