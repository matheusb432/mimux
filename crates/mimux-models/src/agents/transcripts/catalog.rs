//! What the transcript index answers: session rows, turns, search hits, and how far indexing
//! still lags behind the transcripts.

use std::{fmt, time::Duration};

use jiff::Timestamp;
use thiserror::Error;

use super::{
    TranscriptCounts, TranscriptLabel, TranscriptSessionId, TranscriptSessionIdError,
    TranscriptText, TranscriptTokens, TranscriptTurn, TranscriptTurnIndex,
};
use crate::{
    ProjectId, ProjectName,
    agents::{AgentHarness, AgentSubagentType, AgentWorkingDirectory},
    claude_usage::ClaudeAccountName,
};

pub const TRANSCRIPT_SESSIONS_PAGE_MAX: usize = 100;
pub const TRANSCRIPT_SESSIONS_PAGE_DEFAULT: usize = 25;
pub const TRANSCRIPT_SEARCH_HITS_PAGE_MAX: usize = 50;
pub const TRANSCRIPT_SEARCH_HITS_PAGE_DEFAULT: usize = 20;
pub const TRANSCRIPT_TURNS_SHOWN_MAX: u32 = 100;
pub const TRANSCRIPT_TURNS_SHOWN_DEFAULT: u32 = 20;
pub const TRANSCRIPT_SUBAGENTS_SHOWN_MAX: usize = 200;
pub const TRANSCRIPT_TEXT_CHARS_SHOWN_DEFAULT: u32 = 2_000;
/// Stored texts are at most [`super::TRANSCRIPT_TEXT_BYTES_MAX`] bytes, so no text has more
/// characters than this.
pub const TRANSCRIPT_TEXT_CHARS_SHOWN_MAX: u32 = 32 * 1024;
const TRANSCRIPT_PAGE_TOKEN_BYTES_MAX: usize = 256;

/// A Claude or Codex login whose transcripts the index reads; two harnesses may share a name.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TranscriptAccount {
    pub harness: AgentHarness,
    pub name: ClaudeAccountName,
}

/// The sessions a request asks for, as the request names them.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TranscriptFilterRequest {
    /// A registered project's ID or name.
    pub project: Option<String>,
    pub account: Option<ClaudeAccountName>,
    pub harness: Option<AgentHarness>,
    /// Ages such as `24h`, dates, or times, as [`super::TranscriptTimeRange::parse`] reads them.
    pub since: Option<String>,
    pub until: Option<String>,
}

/// Which texts of a turn a search reads.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum TranscriptTextScope {
    Prompts,
    Answers,
    #[default]
    PromptsAndAnswers,
}

/// What the index has not read yet, so an answer can say it is partial.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TranscriptBacklog {
    pub files_pending: u64,
    pub bytes_pending: u64,
    pub pass_running: bool,
}

/// An answer from the index, with what the index had not read when it answered.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TranscriptIndexed<T> {
    pub value: T,
    pub backlog: TranscriptBacklog,
}

/// The registered project a session's first working directory belongs to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TranscriptProject {
    pub id: ProjectId,
    pub name: ProjectName,
}

/// What a session's subagents add up to, their own subagents included.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TranscriptSubagentTotals {
    pub subagents: u64,
    pub tokens: TranscriptTokens,
    pub tool_calls: u64,
    pub tool_failures: u64,
    pub api_retries: u64,
    pub api_errors: u64,
}

/// One session as lists show it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TranscriptSessionRow {
    pub id: TranscriptSessionId,
    pub account: TranscriptAccount,
    pub project: Option<TranscriptProject>,
    pub cwd: Option<AgentWorkingDirectory>,
    pub branch: Option<TranscriptLabel>,
    pub title: Option<TranscriptLabel>,
    pub model: Option<TranscriptLabel>,
    pub started_at: Option<Timestamp>,
    pub last_at: Option<Timestamp>,
    pub turns: u32,
    /// Time from each prompt to its turn's end.
    pub active: Duration,
    /// Time the agent waited on its owner between turns.
    pub waiting: Duration,
    pub tokens: TranscriptTokens,
    pub counts: TranscriptCounts,
    pub subagents: TranscriptSubagentTotals,
}

/// A subagent a session started, as its detail shows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TranscriptSubagentRow {
    pub id: TranscriptSessionId,
    pub agent_type: Option<AgentSubagentType>,
    pub description: Option<TranscriptLabel>,
    pub model: Option<TranscriptLabel>,
    pub started_at: Option<Timestamp>,
    pub last_at: Option<Timestamp>,
    pub turns: u32,
    pub active: Duration,
    pub tokens: TranscriptTokens,
    pub counts: TranscriptCounts,
}

/// One session with a range of its turns, each text cut to the requested length, and its
/// subagents.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TranscriptSessionDetail {
    pub session: TranscriptSessionRow,
    pub turns: Vec<TranscriptTurn>,
    pub subagents: Vec<TranscriptSubagentRow>,
}

/// A turn whose prompt or answer matched a search, with the matching passages.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TranscriptSearchHit {
    pub session: TranscriptSessionRow,
    pub turn: TranscriptTurnIndex,
    pub prompt_at: Timestamp,
    pub prompt_snippet: Option<TranscriptText>,
    pub answer_snippet: Option<TranscriptText>,
}

/// Where a page of sessions or hits continues: opaque to clients, and bound to the filter and
/// order of the request that returned it.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct TranscriptPageToken(String);

impl TranscriptPageToken {
    pub fn try_new(value: String) -> Result<Self, TranscriptPageTokenError> {
        let printable = value.bytes().all(|byte| byte.is_ascii_graphic());
        if value.is_empty() || value.len() > TRANSCRIPT_PAGE_TOKEN_BYTES_MAX || !printable {
            return Err(TranscriptPageTokenError);
        }
        Ok(Self(value))
    }
}

impl AsRef<str> for TranscriptPageToken {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TranscriptPageToken {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("the page token was not issued for this request")]
pub struct TranscriptPageTokenError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TranscriptSessionsPage {
    pub sessions: Vec<TranscriptSessionRow>,
    pub next_page_token: Option<TranscriptPageToken>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TranscriptSearchPage {
    pub hits: Vec<TranscriptSearchHit>,
    pub next_page_token: Option<TranscriptPageToken>,
}

/// The start of a session ID, which names the one session whose ID it starts.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct TranscriptSessionIdPrefix(TranscriptSessionId);

impl TranscriptSessionIdPrefix {
    pub fn try_new(value: String) -> Result<Self, TranscriptSessionIdError> {
        TranscriptSessionId::try_new(value).map(Self)
    }
}

impl AsRef<str> for TranscriptSessionIdPrefix {
    fn as_ref(&self) -> &str {
        self.0.as_ref()
    }
}

impl fmt::Display for TranscriptSessionIdPrefix {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// The turns a request reads: from `from`, at most `count` of them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TranscriptTurnRange {
    from: TranscriptTurnIndex,
    count: u32,
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum TranscriptTurnRangeError {
    #[error("turns are a range such as 4..10, 4.., or one turn such as 4, counted from 0")]
    Syntax,
    #[error("a turn range ends after it starts")]
    Empty,
    #[error("a turn range spans at most {TRANSCRIPT_TURNS_SHOWN_MAX} turns")]
    TooLong,
}

impl TranscriptTurnRange {
    /// The first [`TRANSCRIPT_TURNS_SHOWN_DEFAULT`] turns.
    pub const DEFAULT: Self = Self::starting_at(TranscriptTurnIndex::new(0));

    /// [`TRANSCRIPT_TURNS_SHOWN_DEFAULT`] turns from `from`.
    #[must_use]
    pub const fn starting_at(from: TranscriptTurnIndex) -> Self {
        Self {
            from,
            count: TRANSCRIPT_TURNS_SHOWN_DEFAULT,
        }
    }

    /// Reads `A..B`, the turns from A up to but excluding B, `A..`, and `A`, one turn.
    pub fn parse(text: &str) -> Result<Self, TranscriptTurnRangeError> {
        let index = |digits: &str| {
            (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
                .then(|| digits.parse::<u32>().ok())
                .flatten()
                .ok_or(TranscriptTurnRangeError::Syntax)
        };
        let Some((from, end)) = text.split_once("..") else {
            return Ok(Self {
                from: TranscriptTurnIndex::new(index(text)?),
                count: 1,
            });
        };
        let from = index(from)?;
        if end.is_empty() {
            return Ok(Self::starting_at(TranscriptTurnIndex::new(from)));
        }
        let count = index(end)?
            .checked_sub(from)
            .filter(|count| *count > 0)
            .ok_or(TranscriptTurnRangeError::Empty)?;
        if count > TRANSCRIPT_TURNS_SHOWN_MAX {
            return Err(TranscriptTurnRangeError::TooLong);
        }
        Ok(Self {
            from: TranscriptTurnIndex::new(from),
            count,
        })
    }

    #[must_use]
    pub const fn from(self) -> TranscriptTurnIndex {
        self.from
    }

    /// At most [`TRANSCRIPT_TURNS_SHOWN_MAX`].
    #[must_use]
    pub const fn count(self) -> u32 {
        self.count
    }
}

impl Default for TranscriptTurnRange {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl std::str::FromStr for TranscriptTurnRange {
    type Err = TranscriptTurnRangeError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::parse(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turn_ranges_read_half_open_ranges_open_ends_and_single_turns() {
        let range = |from, count| TranscriptTurnRange {
            from: TranscriptTurnIndex::new(from),
            count,
        };
        assert_eq!(TranscriptTurnRange::parse("4..10"), Ok(range(4, 6)));
        assert_eq!(
            TranscriptTurnRange::parse("4.."),
            Ok(range(4, TRANSCRIPT_TURNS_SHOWN_DEFAULT))
        );
        assert_eq!(TranscriptTurnRange::parse("7"), Ok(range(7, 1)));
        assert_eq!(TranscriptTurnRange::parse("0..100"), Ok(range(0, 100)));
        assert_eq!(
            TranscriptTurnRange::parse("0..101"),
            Err(TranscriptTurnRangeError::TooLong)
        );
        for empty in ["5..5", "6..2"] {
            assert_eq!(
                TranscriptTurnRange::parse(empty),
                Err(TranscriptTurnRangeError::Empty)
            );
        }
        for invalid in ["", "..4", "a..b", "-1..3", "1...3", "+2", "1..=3"] {
            assert_eq!(
                TranscriptTurnRange::parse(invalid),
                Err(TranscriptTurnRangeError::Syntax),
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn page_tokens_are_short_printable_text() {
        assert!(TranscriptPageToken::try_new("s1.00ff.12.3".to_owned()).is_ok());
        for token in [String::new(), "a b".to_owned(), "x".repeat(257)] {
            assert!(TranscriptPageToken::try_new(token).is_err());
        }
    }
}
