//! The main thread's open question calls and the permission requests queued behind them, in
//! the order Claude Code shows their dialogs, and its recently finished calls, which a question
//! reported after its call's end does not reopen.

use crate::agents::{AgentDialogScreen, AgentQuestions, AgentStep, AgentTime, AgentToolUseId};

/// Bounds the requests queued at once; Claude Code queues a script's concurrent requests.
const DIALOGS_QUEUED_MAX: usize = 32;
/// Bounds the finished calls kept to refuse a question whose start reports after its end.
const CALLS_FINISHED_KEPT_MAX: usize = 32;

/// A request whose dialog Claude Code shows or queues.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum AgentQueuedDialog {
    /// A question call, queued until its call ends.
    Questions {
        call: AgentToolUseId,
        questions: AgentQuestions,
    },
    /// A permission request, queued until the agent waits on it; its call is a guess.
    Permission {
        step: AgentStep,
        call: Option<AgentToolUseId>,
    },
}

#[derive(Clone, Debug)]
struct AgentQueuedRequest {
    dialog: AgentQueuedDialog,
    asked_at: AgentTime,
}

#[derive(Clone, Debug, Default)]
pub(super) struct AgentDialogQueue {
    /// Ordered by when each was asked, the order Claude Code shows their dialogs in.
    open: Vec<AgentQueuedRequest>,
    /// The main thread's calls that finished most recently, oldest first.
    finished: Vec<(AgentToolUseId, AgentTime)>,
    /// The latest end among the finished calls no longer kept: a question asked before it may
    /// belong to one of them.
    forgotten_through: Option<AgentTime>,
}

impl AgentDialogQueue {
    /// Notes `call` asking `questions` at `asked_at`. Returns false when the call already finished,
    /// or may have finished among the calls no longer kept.
    pub(super) fn ask(
        &mut self,
        call: AgentToolUseId,
        questions: AgentQuestions,
        asked_at: AgentTime,
    ) -> bool {
        if self.finished.iter().any(|(finished, _)| *finished == call)
            || self
                .forgotten_through
                .is_some_and(|forgotten| asked_at < forgotten)
        {
            return false;
        }
        if self.open.iter().any(|open| open.asks_in(&call)) {
            return true;
        }
        self.insert(AgentQueuedDialog::Questions { call, questions }, asked_at);
        true
    }

    /// Queues a permission request asked at `asked_at` behind the dialogs asked before it.
    pub(super) fn queue_permission(
        &mut self,
        step: AgentStep,
        call: Option<AgentToolUseId>,
        asked_at: AgentTime,
    ) {
        if self.open.iter().any(|open| {
            open.asked_at == asked_at
                && matches!(&open.dialog, AgentQueuedDialog::Permission { step: queued, .. } if queued == &step)
        }) {
            return;
        }
        self.insert(AgentQueuedDialog::Permission { step, call }, asked_at);
    }

    fn insert(&mut self, dialog: AgentQueuedDialog, asked_at: AgentTime) {
        let position = self.open.partition_point(|open| open.asked_at <= asked_at);
        self.open
            .insert(position, AgentQueuedRequest { dialog, asked_at });
        // The dialog shown is the oldest, so the newest drops first.
        self.open.truncate(DIALOGS_QUEUED_MAX);
    }

    /// Whether an open call asks `questions`.
    pub(super) fn asks(&self, questions: &AgentQuestions) -> bool {
        self.open.iter().any(|open| {
            matches!(&open.dialog, AgentQueuedDialog::Questions { questions: asked, .. } if asked == questions)
        })
    }

    /// Whether a question call is open.
    pub(super) fn has_questions(&self) -> bool {
        self.open
            .iter()
            .any(|open| matches!(open.dialog, AgentQueuedDialog::Questions { .. }))
    }

    /// The dialog Claude Code shows of those queued, the oldest.
    pub(super) fn front(&self) -> Option<&AgentQueuedDialog> {
        self.open.first().map(|open| &open.dialog)
    }

    /// Takes the permission request at the front, which the agent waits on from now.
    pub(super) fn take_front_permission(&mut self) -> Option<(AgentStep, Option<AgentToolUseId>)> {
        self.open
            .first()
            .is_some_and(AgentQueuedRequest::is_permission)
            .then(|| self.take_permission_at(0))
            .flatten()
    }

    /// Takes the oldest queued permission request, which the agent waits on from now.
    pub(super) fn take_permission(&mut self) -> Option<(AgentStep, Option<AgentToolUseId>)> {
        let position = self
            .open
            .iter()
            .position(AgentQueuedRequest::is_permission)?;
        self.take_permission_at(position)
    }

    fn take_permission_at(
        &mut self,
        position: usize,
    ) -> Option<(AgentStep, Option<AgentToolUseId>)> {
        match self.open.remove(position).dialog {
            AgentQueuedDialog::Permission { step, call } => Some((step, call)),
            AgentQueuedDialog::Questions { .. } => None,
        }
    }

    /// Moves the open question call whose questions `screen` shows to the front, as Claude Code
    /// shows its dialog first, and returns its call and questions.
    pub(super) fn bring_forward_shown_on(
        &mut self,
        screen: &AgentDialogScreen,
    ) -> Option<(AgentToolUseId, AgentQuestions)> {
        let position = self.open.iter().position(|open| {
            matches!(&open.dialog, AgentQueuedDialog::Questions { questions, .. } if screen.shows_questions(questions))
        })?;
        let mut request = self.open.remove(position);
        if let Some(front) = self.open.first() {
            request.asked_at = request.asked_at.min(front.asked_at);
        }
        self.open.insert(0, request);
        match &self.open.first()?.dialog {
            AgentQueuedDialog::Questions { call, questions } => {
                Some((call.clone(), questions.clone()))
            }
            AgentQueuedDialog::Permission { .. } => None,
        }
    }

    /// Queues a permission request the agent waited on right behind the dialog at the front.
    pub(super) fn queue_permission_next(&mut self, step: AgentStep, call: Option<AgentToolUseId>) {
        let Some(asked_at) = self.open.first().map(|front| front.asked_at) else {
            return;
        };
        self.open.insert(
            1,
            AgentQueuedRequest {
                dialog: AgentQueuedDialog::Permission { step, call },
                asked_at,
            },
        );
        self.open.truncate(DIALOGS_QUEUED_MAX);
    }

    /// Notes the end of a main-thread call at `finished_at`.
    pub(super) fn finish(&mut self, call: &AgentToolUseId, finished_at: AgentTime) {
        self.open.retain(|open| !open.asks_in(call));
        if self.finished.iter().any(|(finished, _)| finished == call) {
            return;
        }
        if self.finished.len() == CALLS_FINISHED_KEPT_MAX {
            let (_, forgotten_at) = self.finished.remove(0);
            self.forgotten_through = self.forgotten_through.max(Some(forgotten_at));
        }
        self.finished.push((call.clone(), finished_at));
    }

    /// Drops the queued permission requests of `call`, which ended, by any thread.
    pub(super) fn finish_permissions(&mut self, call: &AgentToolUseId, at: AgentTime) {
        self.open.retain(|open| {
            at < open.asked_at
                || !matches!(&open.dialog, AgentQueuedDialog::Permission { call: Some(asked), .. } if asked == call)
        });
    }

    /// Forgets the queued requests, which a turn's end or a new prompt leaves behind.
    pub(super) fn stop(&mut self) {
        self.open.clear();
    }
}

impl AgentQueuedRequest {
    const fn is_permission(&self) -> bool {
        matches!(self.dialog, AgentQueuedDialog::Permission { .. })
    }

    fn asks_in(&self, call: &AgentToolUseId) -> bool {
        matches!(&self.dialog, AgentQueuedDialog::Questions { call: asked, .. } if asked == call)
    }
}
