//! The main thread's open question calls, in the order Claude Code shows their dialogs, and its
//! recently finished calls, which a question reported after its call's end does not reopen.

use crate::agents::{AgentQuestions, AgentTime, AgentToolUseId};

/// Bounds the question calls open at once; Claude Code queues a script's concurrent questions.
const QUESTION_CALLS_OPEN_MAX: usize = 32;
/// Bounds the finished calls kept to refuse a question whose start reports after its end.
const CALLS_FINISHED_KEPT_MAX: usize = 32;

#[derive(Clone, Debug)]
struct AgentQuestionCall {
    call: AgentToolUseId,
    questions: AgentQuestions,
    asked_at: AgentTime,
}

#[derive(Clone, Debug, Default)]
pub(super) struct AgentQuestionCalls {
    /// Ordered by when each was asked, the order Claude Code shows their dialogs in.
    open: Vec<AgentQuestionCall>,
    /// The main thread's calls that finished most recently, oldest first.
    finished: Vec<(AgentToolUseId, AgentTime)>,
    /// The latest end among the finished calls no longer kept: a question asked before it may
    /// belong to one of them.
    forgotten_through: Option<AgentTime>,
}

impl AgentQuestionCalls {
    /// Notes `call` asking `questions` at `asked_at`. Returns false when the call already
    /// finished, or may have finished among the calls no longer kept.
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
        if self.open.iter().any(|open| open.call == call) {
            return true;
        }
        let position = self.open.partition_point(|open| open.asked_at <= asked_at);
        self.open.insert(
            position,
            AgentQuestionCall {
                call,
                questions,
                asked_at,
            },
        );
        // The dialog shown is the oldest, so the newest drops first.
        self.open.truncate(QUESTION_CALLS_OPEN_MAX);
        true
    }

    /// Whether an open call asks `questions`.
    pub(super) fn asks(&self, questions: &AgentQuestions) -> bool {
        self.open.iter().any(|open| open.questions == *questions)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.open.is_empty()
    }

    /// The call whose dialog Claude Code shows, the oldest open one, with its questions.
    pub(super) fn shown(&self) -> Option<(&AgentToolUseId, &AgentQuestions)> {
        self.open.first().map(|open| (&open.call, &open.questions))
    }

    /// Notes the end of a main-thread call at `finished_at`.
    pub(super) fn finish(&mut self, call: &AgentToolUseId, finished_at: AgentTime) {
        self.open.retain(|open| open.call != *call);
        if self.finished.iter().any(|(finished, _)| finished == call) {
            return;
        }
        if self.finished.len() == CALLS_FINISHED_KEPT_MAX {
            let (_, forgotten_at) = self.finished.remove(0);
            self.forgotten_through = self.forgotten_through.max(Some(forgotten_at));
        }
        self.finished.push((call.clone(), finished_at));
    }

    /// Forgets the open calls, which a turn's end or a new prompt leaves behind.
    pub(super) fn stop(&mut self) {
        self.open.clear();
    }
}
