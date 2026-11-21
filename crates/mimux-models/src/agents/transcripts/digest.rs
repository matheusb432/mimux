use std::time::Duration;

use jiff::Timestamp;

use super::{
    TranscriptEvent, TranscriptFacts, TranscriptLine, TranscriptMessageId, TranscriptText,
    TranscriptTitle, TranscriptTokens,
};
use crate::agents::AgentHarness;

/// How a harness reports token use.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TranscriptTokenAccounting {
    /// Each response reports its own use, repeated on every record of the response, as Claude
    /// Code does.
    PerMessage,
    /// Each report is the session's running total, as Codex's `token_count` is.
    Cumulative,
}

impl TranscriptTokenAccounting {
    #[must_use]
    pub const fn for_harness(harness: AgentHarness) -> Self {
        match harness {
            AgentHarness::ClaudeCode => Self::PerMessage,
            AgentHarness::Codex => Self::Cumulative,
        }
    }
}

/// A session's token totals, and what counting the next report needs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TranscriptTokenLedger {
    PerMessage {
        totals: TranscriptTokens,
        /// The latest response and its use: records of one response are consecutive, so a
        /// repeat replaces this share instead of adding to it.
        last_message: Option<(TranscriptMessageId, TranscriptTokens)>,
    },
    Cumulative {
        /// What earlier runs of the session reported before its total restarted, as Codex's does
        /// when a session resumes.
        base: TranscriptTokens,
        latest: TranscriptTokens,
    },
}

/// The share of the totals one report replaces.
struct TokenShare {
    retracted: TranscriptTokens,
    added: TranscriptTokens,
}

impl TranscriptTokenLedger {
    #[must_use]
    pub const fn new(accounting: TranscriptTokenAccounting) -> Self {
        match accounting {
            TranscriptTokenAccounting::PerMessage => Self::PerMessage {
                totals: TranscriptTokens::ZERO,
                last_message: None,
            },
            TranscriptTokenAccounting::Cumulative => Self::Cumulative {
                base: TranscriptTokens::ZERO,
                latest: TranscriptTokens::ZERO,
            },
        }
    }

    #[must_use]
    pub fn totals(&self) -> TranscriptTokens {
        match self {
            Self::PerMessage { totals, .. } => *totals,
            Self::Cumulative { base, latest } => base.saturating_add(*latest),
        }
    }

    fn record(
        &mut self,
        message_id: Option<TranscriptMessageId>,
        tokens: TranscriptTokens,
    ) -> TokenShare {
        let share = match self {
            Self::PerMessage { last_message, .. } => match (message_id, last_message) {
                (Some(id), Some((last_id, last_tokens))) if id == *last_id => TokenShare {
                    retracted: std::mem::replace(last_tokens, tokens),
                    added: tokens,
                },
                (id, last_message) => {
                    *last_message = id.map(|id| (id, tokens));
                    TokenShare {
                        retracted: TranscriptTokens::ZERO,
                        added: tokens,
                    }
                }
            },
            Self::Cumulative { base, latest } if tokens.any_below(*latest) => {
                *base = base.saturating_add(std::mem::replace(latest, tokens));
                TokenShare {
                    retracted: TranscriptTokens::ZERO,
                    added: tokens,
                }
            }
            Self::Cumulative { latest, .. } => TokenShare {
                retracted: std::mem::replace(latest, tokens),
                added: tokens,
            },
        };
        if let Self::PerMessage { totals, .. } = self {
            *totals = totals.replace_share(share.retracted, share.added);
        }
        share
    }
}

/// A turn's position in its session, from zero.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TranscriptTurnIndex(u32);

impl TranscriptTurnIndex {
    #[must_use]
    pub const fn new(value: u32) -> Self {
        Self(value)
    }

    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// One prompt and the work up to the next: it ends at its latest record.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TranscriptTurn {
    pub index: TranscriptTurnIndex,
    pub prompt_at: Timestamp,
    pub end_at: Timestamp,
    /// How long the agent waited on its owner between the previous turn's end and this prompt.
    pub waiting_before: Duration,
    pub prompt: TranscriptText,
    pub answer: Option<TranscriptText>,
    /// The response the answer came from, so a later block of the same response extends it.
    pub answer_message_id: Option<TranscriptMessageId>,
    pub tool_calls: u64,
    pub tool_failures: u64,
    pub tokens: TranscriptTokens,
}

impl TranscriptTurn {
    #[must_use]
    pub fn active(&self) -> Duration {
        elapsed(self.prompt_at, self.end_at)
    }

    fn apply_answer(&mut self, message_id: Option<TranscriptMessageId>, text: TranscriptText) {
        let continues = message_id.is_some() && message_id == self.answer_message_id;
        self.answer = Some(match self.answer.take() {
            Some(answer) if continues => answer.join(&text),
            _ => text,
        });
        self.answer_message_id = message_id;
    }
}

fn elapsed(from: Timestamp, to: Timestamp) -> Duration {
    Duration::try_from(to.duration_since(from)).unwrap_or(Duration::ZERO)
}

/// Session-wide counts of what went wrong or happened besides turns.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TranscriptCounts {
    pub tool_calls: u64,
    pub tool_failures: u64,
    pub api_retries: u64,
    pub api_errors: u64,
    pub interrupts: u64,
    pub compactions: u64,
}

/// A digest's resumable state, plain values a store persists and hands back to
/// [`TranscriptDigest::resume`]. Completed turns are not part of it: the store keeps them as it
/// takes them from [`TranscriptDigest::take_completed_turns`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TranscriptDigestState {
    pub facts: TranscriptFacts,
    pub title: Option<TranscriptTitle>,
    pub started_at: Option<Timestamp>,
    pub last_at: Option<Timestamp>,
    pub turns_completed: u32,
    pub active_completed: Duration,
    pub waiting: Duration,
    pub tokens: TranscriptTokenLedger,
    pub counts: TranscriptCounts,
    /// The latest turn, which the next prompt completes.
    pub open_turn: Option<TranscriptTurn>,
}

impl TranscriptDigestState {
    #[must_use]
    pub fn new(accounting: TranscriptTokenAccounting) -> Self {
        Self {
            facts: TranscriptFacts::default(),
            title: None,
            started_at: None,
            last_at: None,
            turns_completed: 0,
            active_completed: Duration::ZERO,
            waiting: Duration::ZERO,
            tokens: TranscriptTokenLedger::new(accounting),
            counts: TranscriptCounts::default(),
            open_turn: None,
        }
    }
}

/// One session's statistics and turns, built one transcript line at a time.
///
/// Feeding a transcript in one pass or in pieces, persisting [`Self::state`] and resuming
/// between them, yields the same state and the same turns.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TranscriptDigest {
    state: TranscriptDigestState,
    completed_turns: Vec<TranscriptTurn>,
}

impl TranscriptDigest {
    #[must_use]
    pub fn new(accounting: TranscriptTokenAccounting) -> Self {
        Self::resume(TranscriptDigestState::new(accounting))
    }

    #[must_use]
    pub const fn resume(state: TranscriptDigestState) -> Self {
        Self {
            state,
            completed_turns: Vec::new(),
        }
    }

    #[must_use]
    pub const fn state(&self) -> &TranscriptDigestState {
        &self.state
    }

    /// Turns completed since the digest was made or this was last called, oldest first. Taking
    /// them as lines arrive bounds what the digest holds.
    pub fn take_completed_turns(&mut self) -> Vec<TranscriptTurn> {
        std::mem::take(&mut self.completed_turns)
    }

    #[must_use]
    pub const fn open_turn(&self) -> Option<&TranscriptTurn> {
        self.state.open_turn.as_ref()
    }

    #[must_use]
    pub const fn started_at(&self) -> Option<Timestamp> {
        self.state.started_at
    }

    #[must_use]
    pub const fn last_at(&self) -> Option<Timestamp> {
        self.state.last_at
    }

    #[must_use]
    pub fn turns(&self) -> u32 {
        self.state
            .turns_completed
            .saturating_add(u32::from(self.state.open_turn.is_some()))
    }

    /// Time from each prompt to its turn's end, the open turn included.
    #[must_use]
    pub fn active(&self) -> Duration {
        let open = self
            .state
            .open_turn
            .as_ref()
            .map_or(Duration::ZERO, TranscriptTurn::active);
        self.state.active_completed.saturating_add(open)
    }

    #[must_use]
    pub const fn waiting(&self) -> Duration {
        self.state.waiting
    }

    #[must_use]
    pub fn tokens(&self) -> TranscriptTokens {
        self.state.tokens.totals()
    }

    #[must_use]
    pub const fn counts(&self) -> TranscriptCounts {
        self.state.counts
    }

    #[must_use]
    pub const fn facts(&self) -> &TranscriptFacts {
        &self.state.facts
    }

    #[must_use]
    pub const fn title(&self) -> Option<&TranscriptTitle> {
        self.state.title.as_ref()
    }

    /// Applies a line's events, unless the line replays a parent session's history.
    pub fn apply_line(&mut self, line: TranscriptLine) {
        let inherited = line
            .ordinal
            .zip(self.state.facts.inherited_history_end)
            .is_some_and(|(ordinal, end)| ordinal < end);
        if inherited {
            return;
        }
        for event in line.events {
            self.apply(event);
        }
    }

    pub fn apply(&mut self, event: TranscriptEvent) {
        if let Some(at) = event.at() {
            self.note_time(at, matches!(event, TranscriptEvent::Prompt { .. }));
        }
        let state = &mut self.state;
        match event {
            TranscriptEvent::Session(facts) => merge_facts(&mut state.facts, facts),
            TranscriptEvent::Title(title) => {
                if state
                    .title
                    .as_ref()
                    .is_none_or(|kept| title.source >= kept.source)
                {
                    state.title = Some(title);
                }
            }
            TranscriptEvent::Prompt { at, text } => self.open_turn_at(at, text),
            TranscriptEvent::AssistantMessage {
                message_id, text, ..
            } => {
                if let (Some(turn), Some(text)) = (state.open_turn.as_mut(), text) {
                    turn.apply_answer(message_id, text);
                }
            }
            TranscriptEvent::TokenUsage {
                message_id, tokens, ..
            } => {
                let share = state.tokens.record(message_id, tokens);
                if let Some(turn) = state.open_turn.as_mut() {
                    turn.tokens = turn.tokens.replace_share(share.retracted, share.added);
                }
            }
            TranscriptEvent::ToolCall { .. } => {
                state.counts.tool_calls = state.counts.tool_calls.saturating_add(1);
                if let Some(turn) = state.open_turn.as_mut() {
                    turn.tool_calls = turn.tool_calls.saturating_add(1);
                }
            }
            TranscriptEvent::ToolFailure { .. } => {
                state.counts.tool_failures = state.counts.tool_failures.saturating_add(1);
                if let Some(turn) = state.open_turn.as_mut() {
                    turn.tool_failures = turn.tool_failures.saturating_add(1);
                }
            }
            TranscriptEvent::ApiRetry { .. } => {
                state.counts.api_retries = state.counts.api_retries.saturating_add(1);
            }
            TranscriptEvent::ApiError { .. } => {
                state.counts.api_errors = state.counts.api_errors.saturating_add(1);
            }
            TranscriptEvent::Interrupt { .. } => {
                state.counts.interrupts = state.counts.interrupts.saturating_add(1);
            }
            TranscriptEvent::Compaction { .. } => {
                state.counts.compactions = state.counts.compactions.saturating_add(1);
            }
            TranscriptEvent::TurnEnd { final_answer, .. } => {
                if let (Some(turn), Some(answer)) = (state.open_turn.as_mut(), final_answer) {
                    turn.answer = Some(answer);
                    turn.answer_message_id = None;
                }
            }
            TranscriptEvent::Activity { .. } => {}
        }
    }

    /// Moves the session's span, and the open turn's end unless a prompt starts the next turn.
    fn note_time(&mut self, at: Timestamp, starts_turn: bool) {
        let state = &mut self.state;
        state.started_at = Some(state.started_at.map_or(at, |started| started.min(at)));
        state.last_at = Some(state.last_at.map_or(at, |last| last.max(at)));
        if let Some(turn) = state.open_turn.as_mut().filter(|_| !starts_turn) {
            turn.end_at = turn.end_at.max(at);
        }
    }

    fn open_turn_at(&mut self, at: Timestamp, prompt: TranscriptText) {
        let state = &mut self.state;
        let previous = state.open_turn.take();
        let waiting_before = previous
            .as_ref()
            .map_or(Duration::ZERO, |turn| elapsed(turn.end_at, at));
        if let Some(turn) = previous {
            state.active_completed = state.active_completed.saturating_add(turn.active());
            state.turns_completed = state.turns_completed.saturating_add(1);
            self.completed_turns.push(turn);
        }
        state.waiting = state.waiting.saturating_add(waiting_before);
        state.open_turn = Some(TranscriptTurn {
            index: TranscriptTurnIndex(state.turns_completed),
            prompt_at: at,
            end_at: at,
            waiting_before,
            prompt,
            answer: None,
            answer_message_id: None,
            tool_calls: 0,
            tool_failures: 0,
            tokens: TranscriptTokens::ZERO,
        });
    }
}

fn merge_facts(kept: &mut TranscriptFacts, facts: TranscriptFacts) {
    let TranscriptFacts {
        session_id,
        parent_session_id,
        cwd,
        git_branch,
        harness_version,
        model,
        inherited_history_end,
    } = facts;
    kept.session_id = kept.session_id.take().or(session_id);
    kept.parent_session_id = kept.parent_session_id.take().or(parent_session_id);
    kept.cwd = kept.cwd.take().or(cwd);
    kept.git_branch = kept.git_branch.take().or(git_branch);
    kept.harness_version = kept.harness_version.take().or(harness_version);
    kept.inherited_history_end = kept.inherited_history_end.or(inherited_history_end);
    if model.is_some() {
        kept.model = model;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::{
        AgentWorkingDirectory,
        transcripts::{
            TranscriptLabel, TranscriptOrdinal, TranscriptSessionId, TranscriptTitleSource,
            TranscriptTokenCount,
        },
    };

    fn at(seconds: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + seconds).unwrap()
    }

    fn text(value: &str) -> TranscriptText {
        TranscriptText::new(value)
    }

    fn message_id(value: &str) -> Option<TranscriptMessageId> {
        TranscriptMessageId::try_new(value.to_owned()).ok()
    }

    fn tokens(input: u64, output: u64) -> TranscriptTokens {
        TranscriptTokens {
            input: TranscriptTokenCount::new(input),
            output: TranscriptTokenCount::new(output),
            ..TranscriptTokens::ZERO
        }
    }

    fn prompt(seconds: i64, value: &str) -> TranscriptEvent {
        TranscriptEvent::Prompt {
            at: at(seconds),
            text: text(value),
        }
    }

    fn answer(seconds: i64, id: &str, value: &str) -> TranscriptEvent {
        TranscriptEvent::AssistantMessage {
            at: at(seconds),
            message_id: message_id(id),
            text: Some(text(value)),
        }
    }

    fn usage(seconds: i64, id: Option<&str>, input: u64, output: u64) -> TranscriptEvent {
        TranscriptEvent::TokenUsage {
            at: at(seconds),
            message_id: id.and_then(message_id),
            tokens: tokens(input, output),
        }
    }

    fn digest_of(
        accounting: TranscriptTokenAccounting,
        events: impl IntoIterator<Item = TranscriptEvent>,
    ) -> TranscriptDigest {
        let mut digest = TranscriptDigest::new(accounting);
        for event in events {
            digest.apply(event);
        }
        digest
    }

    #[test]
    fn prompts_split_turns_that_end_at_their_latest_record() {
        let mut digest = digest_of(
            TranscriptTokenAccounting::PerMessage,
            [
                TranscriptEvent::Activity { at: at(-50) },
                prompt(0, "first"),
                TranscriptEvent::Activity { at: at(5) },
                answer(10, "m1", "done"),
                TranscriptEvent::Activity { at: at(8) },
                prompt(100, "second"),
                TranscriptEvent::ToolCall { at: at(130) },
            ],
        );
        assert_eq!(digest.started_at(), Some(at(-50)));
        assert_eq!(digest.last_at(), Some(at(130)));
        assert_eq!(digest.turns(), 2);
        assert_eq!(digest.active(), Duration::from_secs(40));
        assert_eq!(digest.waiting(), Duration::from_secs(90));
        let completed = digest.take_completed_turns();
        assert_eq!(completed.len(), 1);
        let first = &completed[0];
        assert_eq!(first.index, TranscriptTurnIndex::new(0));
        assert_eq!((first.prompt_at, first.end_at), (at(0), at(10)));
        assert_eq!(first.waiting_before, Duration::ZERO);
        assert_eq!(first.prompt, text("first"));
        assert_eq!(first.answer, Some(text("done")));
        let open = digest.open_turn().unwrap();
        assert_eq!(open.index, TranscriptTurnIndex::new(1));
        assert_eq!(open.waiting_before, Duration::from_secs(90));
        assert_eq!(open.active(), Duration::from_secs(30));
        assert_eq!(open.tool_calls, 1);
        assert_eq!(digest.take_completed_turns(), []);
    }

    #[test]
    fn per_message_usage_counts_each_response_once_at_its_latest_report() {
        let digest = digest_of(
            TranscriptTokenAccounting::PerMessage,
            [
                usage(-1, None, 3, 0),
                prompt(0, "go"),
                usage(1, Some("m1"), 10, 2),
                usage(2, Some("m1"), 10, 40),
                usage(3, Some("m2"), 5, 5),
                usage(4, None, 1, 1),
            ],
        );
        assert_eq!(digest.tokens(), tokens(19, 46));
        assert_eq!(digest.open_turn().unwrap().tokens, tokens(16, 46));
    }

    #[test]
    fn cumulative_usage_keeps_the_latest_total_and_charges_turns_their_growth() {
        let mut digest = digest_of(
            TranscriptTokenAccounting::Cumulative,
            [
                usage(-1, None, 100, 10),
                prompt(0, "one"),
                usage(1, None, 150, 30),
                usage(2, None, 180, 40),
                prompt(10, "two"),
                usage(11, None, 300, 90),
            ],
        );
        assert_eq!(digest.tokens(), tokens(300, 90));
        assert_eq!(digest.take_completed_turns()[0].tokens, tokens(80, 30));
        assert_eq!(digest.open_turn().unwrap().tokens, tokens(120, 50));
    }

    #[test]
    fn a_cumulative_total_that_restarts_adds_to_what_came_before_and_charges_the_turn_its_new_value()
     {
        let mut digest = digest_of(
            TranscriptTokenAccounting::Cumulative,
            [
                usage(-1, None, 100, 10),
                prompt(0, "one"),
                usage(1, None, 150, 30),
                prompt(10, "two"),
                usage(11, None, 20, 35),
                usage(12, None, 60, 39),
            ],
        );
        assert_eq!(digest.tokens(), tokens(210, 69));
        assert_eq!(digest.take_completed_turns()[0].tokens, tokens(50, 20));
        assert_eq!(digest.open_turn().unwrap().tokens, tokens(60, 39));
    }

    #[test]
    fn the_answer_is_the_last_response_text_unless_the_harness_names_one() {
        let digest = digest_of(
            TranscriptTokenAccounting::PerMessage,
            [
                prompt(0, "go"),
                answer(1, "m1", "thinking aloud"),
                TranscriptEvent::ToolCall { at: at(2) },
                answer(3, "m2", "part one"),
                answer(4, "m2", "part two"),
                TranscriptEvent::AssistantMessage {
                    at: at(5),
                    message_id: message_id("m3"),
                    text: None,
                },
                TranscriptEvent::TurnEnd {
                    at: at(6),
                    final_answer: None,
                },
            ],
        );
        let turn = digest.open_turn().unwrap();
        assert_eq!(turn.answer, Some(text("part one\n\npart two")));
        assert_eq!(turn.end_at, at(6));

        let named = digest_of(
            TranscriptTokenAccounting::Cumulative,
            [
                prompt(0, "go"),
                answer(1, "m1", "commentary"),
                TranscriptEvent::TurnEnd {
                    at: at(2),
                    final_answer: Some(text("final")),
                },
            ],
        );
        assert_eq!(named.open_turn().unwrap().answer, Some(text("final")));
    }

    #[test]
    fn failures_and_interruptions_count_without_opening_turns() {
        let digest = digest_of(
            TranscriptTokenAccounting::PerMessage,
            [
                TranscriptEvent::Compaction { at: at(-2) },
                prompt(0, "go"),
                TranscriptEvent::ToolCall { at: at(1) },
                TranscriptEvent::ToolCall { at: at(2) },
                TranscriptEvent::ToolFailure { at: at(2) },
                TranscriptEvent::ApiRetry { at: at(3) },
                TranscriptEvent::ApiRetry { at: at(4) },
                TranscriptEvent::ApiError { at: at(5) },
                TranscriptEvent::Interrupt { at: at(6) },
            ],
        );
        assert_eq!(
            digest.counts(),
            TranscriptCounts {
                tool_calls: 2,
                tool_failures: 1,
                api_retries: 2,
                api_errors: 1,
                interrupts: 1,
                compactions: 1,
            }
        );
        assert_eq!(digest.turns(), 1);
        let turn = digest.open_turn().unwrap();
        assert_eq!((turn.tool_calls, turn.tool_failures), (2, 1));
        assert_eq!(turn.end_at, at(6));
    }

    #[test]
    fn facts_keep_their_first_value_and_the_latest_model_and_titles_their_priority() {
        let label = |value: &str| TranscriptLabel::from_text(value);
        let facts = |cwd: &str, model: &str| TranscriptFacts {
            cwd: AgentWorkingDirectory::try_new(cwd.to_owned()).ok(),
            model: label(model),
            ..TranscriptFacts::default()
        };
        let title = |value: &str, source| {
            TranscriptEvent::Title(TranscriptTitle {
                text: label(value).unwrap(),
                source,
            })
        };
        let digest = digest_of(
            TranscriptTokenAccounting::PerMessage,
            [
                TranscriptEvent::Session(facts("/first", "model-a")),
                TranscriptEvent::Session(facts("/second", "model-b")),
                title("custom", TranscriptTitleSource::Custom),
                title("generated", TranscriptTitleSource::Generated),
                title("renamed", TranscriptTitleSource::Custom),
            ],
        );
        assert_eq!(
            digest.facts().cwd.as_ref().map(AsRef::as_ref),
            Some("/first")
        );
        assert_eq!(digest.facts().model, label("model-b"));
        assert_eq!(
            digest.title().map(|title| title.text.as_ref()),
            Some("renamed")
        );
        assert_eq!(digest.started_at(), None);
    }

    #[test]
    fn lines_replaying_a_parent_history_are_skipped() {
        let line = |ordinal, events| TranscriptLine {
            ordinal: Some(TranscriptOrdinal::new(ordinal)),
            events,
        };
        let mut digest = TranscriptDigest::new(TranscriptTokenAccounting::Cumulative);
        digest.apply_line(line(
            0,
            vec![TranscriptEvent::Session(TranscriptFacts {
                session_id: TranscriptSessionId::try_new("child".to_owned()).ok(),
                inherited_history_end: Some(TranscriptOrdinal::new(3)),
                ..TranscriptFacts::default()
            })],
        ));
        digest.apply_line(line(
            1,
            vec![TranscriptEvent::Session(TranscriptFacts {
                session_id: TranscriptSessionId::try_new("parent".to_owned()).ok(),
                ..TranscriptFacts::default()
            })],
        ));
        digest.apply_line(line(2, vec![TranscriptEvent::Compaction { at: at(0) }]));
        digest.apply_line(line(3, vec![TranscriptEvent::ToolCall { at: at(1) }]));
        assert_eq!(
            digest.facts().session_id.as_ref().map(AsRef::as_ref),
            Some("child")
        );
        assert_eq!(digest.counts().compactions, 0);
        assert_eq!(digest.counts().tool_calls, 1);
        assert_eq!(digest.started_at(), Some(at(1)));
    }

    fn session_events() -> Vec<TranscriptEvent> {
        vec![
            TranscriptEvent::Session(TranscriptFacts {
                session_id: TranscriptSessionId::try_new("s1".to_owned()).ok(),
                ..TranscriptFacts::default()
            }),
            TranscriptEvent::Activity { at: at(-5) },
            usage(-4, None, 7, 1),
            prompt(0, "first"),
            answer(1, "m1", "looking"),
            usage(1, Some("m1"), 10, 1),
            TranscriptEvent::ToolCall { at: at(2) },
            usage(2, Some("m1"), 10, 9),
            TranscriptEvent::ToolFailure { at: at(3) },
            answer(4, "m2", "half"),
            answer(5, "m2", "whole"),
            usage(5, Some("m2"), 20, 4),
            TranscriptEvent::TurnEnd {
                at: at(6),
                final_answer: None,
            },
            TranscriptEvent::Interrupt { at: at(40) },
            prompt(50, "second"),
            TranscriptEvent::ApiRetry { at: at(51) },
            usage(52, Some("m3"), 30, 3),
            TranscriptEvent::Compaction { at: at(53) },
            TranscriptEvent::TurnEnd {
                at: at(54),
                final_answer: Some(text("named")),
            },
            prompt(90, "third"),
            usage(91, Some("m3"), 30, 8),
            usage(92, None, 4, 2),
            usage(93, Some("m5"), 9, 3),
            answer(94, "m4", "last"),
        ]
    }

    #[test]
    fn resuming_from_persisted_state_at_any_point_equals_one_pass() {
        for accounting in [
            TranscriptTokenAccounting::PerMessage,
            TranscriptTokenAccounting::Cumulative,
        ] {
            let events = session_events();
            let mut whole = digest_of(accounting, events.clone());
            let whole_turns = whole.take_completed_turns();
            for split in 0..=events.len() {
                let (head, tail) = events.split_at(split);
                let mut first = digest_of(accounting, head.iter().cloned());
                let mut turns = first.take_completed_turns();
                let persisted = first.state().clone();
                let mut resumed = TranscriptDigest::resume(persisted);
                tail.iter().cloned().for_each(|event| resumed.apply(event));
                turns.extend(resumed.take_completed_turns());
                assert_eq!(
                    resumed.state(),
                    whole.state(),
                    "{accounting:?} split at {split}"
                );
                assert_eq!(turns, whole_turns, "{accounting:?} split at {split}");
            }
        }
    }
}
