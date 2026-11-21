//! What Claude Code and Codex session transcripts record, digested into per-session statistics
//! and turns that a store can persist and resume.

mod catalog;
mod digest;
mod event;
mod project_match;
mod search_query;
mod time_range;

use std::fmt;

pub use catalog::{
    TRANSCRIPT_SEARCH_HITS_PAGE_DEFAULT, TRANSCRIPT_SEARCH_HITS_PAGE_MAX,
    TRANSCRIPT_SESSIONS_PAGE_DEFAULT, TRANSCRIPT_SESSIONS_PAGE_MAX, TRANSCRIPT_SUBAGENTS_SHOWN_MAX,
    TRANSCRIPT_TEXT_CHARS_SHOWN_DEFAULT, TRANSCRIPT_TEXT_CHARS_SHOWN_MAX,
    TRANSCRIPT_TURNS_SHOWN_DEFAULT, TRANSCRIPT_TURNS_SHOWN_MAX, TranscriptAccount,
    TranscriptBacklog, TranscriptFilterRequest, TranscriptIndexed, TranscriptPageToken,
    TranscriptPageTokenError, TranscriptProject, TranscriptSearchHit, TranscriptSearchPage,
    TranscriptSessionDetail, TranscriptSessionIdPrefix, TranscriptSessionRow,
    TranscriptSessionsPage, TranscriptSubagentRow, TranscriptSubagentTotals, TranscriptTextScope,
    TranscriptTurnRange, TranscriptTurnRangeError,
};
pub use digest::{
    TranscriptCounts, TranscriptDigest, TranscriptDigestState, TranscriptTokenAccounting,
    TranscriptTokenLedger, TranscriptTurn, TranscriptTurnIndex,
};
pub use event::{
    TranscriptEvent, TranscriptFacts, TranscriptLine, TranscriptTitle, TranscriptTitleSource,
};
pub use project_match::{project_for_cwd, project_match_length};
pub use search_query::{
    TRANSCRIPT_SEARCH_QUERY_CHARS_MAX, TRANSCRIPT_SEARCH_TERMS_MAX, TranscriptSearchQuery,
    TranscriptSearchQueryError, TranscriptSearchTerm,
};
use thiserror::Error;
pub use time_range::{TranscriptTimeBound, TranscriptTimeRange, TranscriptTimeRangeError};

use super::{AGENT_IDENTIFIER_BYTES_MAX, is_identifier};
use crate::text::bounded_text;

/// Bounds each prompt and answer text a digest keeps.
pub const TRANSCRIPT_TEXT_BYTES_MAX: usize = 32 * 1024;
const TRANSCRIPT_LABEL_CHARS_MAX: usize = 256;

/// A harness session: Claude Code's session UUID or subagent ID, or Codex's thread ID.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TranscriptSessionId(String);

impl TranscriptSessionId {
    pub fn try_new(value: String) -> Result<Self, TranscriptSessionIdError> {
        if is_identifier(&value, AGENT_IDENTIFIER_BYTES_MAX) {
            Ok(Self(value))
        } else {
            Err(TranscriptSessionIdError)
        }
    }
}

impl AsRef<str> for TranscriptSessionId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TranscriptSessionId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("transcript session IDs are 1 to 128 ASCII letters, digits, hyphens, or underscores")]
pub struct TranscriptSessionIdError;

/// One model response, Claude Code's `message.id`, which every record of the response repeats.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct TranscriptMessageId(String);

impl TranscriptMessageId {
    pub fn try_new(value: String) -> Result<Self, TranscriptMessageIdError> {
        if is_identifier(&value, AGENT_IDENTIFIER_BYTES_MAX) {
            Ok(Self(value))
        } else {
            Err(TranscriptMessageIdError)
        }
    }
}

impl AsRef<str> for TranscriptMessageId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("transcript message IDs are 1 to 128 ASCII letters, digits, hyphens, or underscores")]
pub struct TranscriptMessageIdError;

/// A record's position in a Codex rollout, its `ordinal`.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TranscriptOrdinal(u64);

impl TranscriptOrdinal {
    #[must_use]
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// A prompt or answer, cut at a character boundary to [`TRANSCRIPT_TEXT_BYTES_MAX`] bytes.
#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub struct TranscriptText(String);

impl TranscriptText {
    /// Trims surrounding whitespace and keeps at most [`TRANSCRIPT_TEXT_BYTES_MAX`] bytes.
    #[must_use]
    pub fn new(raw: &str) -> Self {
        let trimmed = raw.trim();
        let end = trimmed.floor_char_boundary(TRANSCRIPT_TEXT_BYTES_MAX);
        Self(trimmed[..end].trim_end().to_owned())
    }

    /// Joins texts with a blank line between them, within the same bound.
    #[must_use]
    pub fn join(&self, next: &Self) -> Self {
        if self.0.is_empty() {
            return next.clone();
        }
        Self::new(&format!("{}\n\n{}", self.0, next.0))
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Keeps at most `chars_max` characters, ending a cut text with an ellipsis within them.
    #[must_use]
    pub fn truncated_to_chars(&self, chars_max: usize) -> Self {
        match self.0.char_indices().nth(chars_max) {
            None => self.clone(),
            Some(_) if chars_max == 0 => Self(String::new()),
            Some(_) => {
                let keep_end = self
                    .0
                    .char_indices()
                    .nth(chars_max - 1)
                    .map_or(self.0.len(), |(index, _)| index);
                Self(format!("{}…", self.0[..keep_end].trim_end()))
            }
        }
    }
}

impl AsRef<str> for TranscriptText {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TranscriptText {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

bounded_text!(
    /// A short printable value a transcript names, such as a title, branch, model, or version.
    TranscriptLabel,
    TranscriptLabelError,
    TRANSCRIPT_LABEL_CHARS_MAX,
    "transcript labels are empty, unprintable, or too long"
);

/// Tokens of one kind a model call or session used.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TranscriptTokenCount(u64);

impl TranscriptTokenCount {
    #[must_use]
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    #[must_use]
    const fn saturating_add(self, other: Self) -> Self {
        Self(self.0.saturating_add(other.0))
    }

    #[must_use]
    const fn saturating_sub(self, other: Self) -> Self {
        Self(self.0.saturating_sub(other.0))
    }
}

/// Token use split the way both harnesses bill it: input outside the cache, cache reads, cache
/// writes, and output.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct TranscriptTokens {
    pub input: TranscriptTokenCount,
    pub cache_read: TranscriptTokenCount,
    pub cache_write: TranscriptTokenCount,
    pub output: TranscriptTokenCount,
}

impl TranscriptTokens {
    pub const ZERO: Self = Self {
        input: TranscriptTokenCount(0),
        cache_read: TranscriptTokenCount(0),
        cache_write: TranscriptTokenCount(0),
        output: TranscriptTokenCount(0),
    };

    fn zip(
        self,
        other: Self,
        combine: fn(TranscriptTokenCount, TranscriptTokenCount) -> TranscriptTokenCount,
    ) -> Self {
        Self {
            input: combine(self.input, other.input),
            cache_read: combine(self.cache_read, other.cache_read),
            cache_write: combine(self.cache_write, other.cache_write),
            output: combine(self.output, other.output),
        }
    }

    #[must_use]
    pub fn saturating_add(self, other: Self) -> Self {
        self.zip(other, TranscriptTokenCount::saturating_add)
    }

    /// Every kind added up.
    #[must_use]
    pub const fn total(self) -> u64 {
        self.input
            .0
            .saturating_add(self.cache_read.0)
            .saturating_add(self.cache_write.0)
            .saturating_add(self.output.0)
    }

    /// Whether any count is below `other`'s.
    #[must_use]
    pub const fn any_below(self, other: Self) -> bool {
        self.input.0 < other.input.0
            || self.cache_read.0 < other.cache_read.0
            || self.cache_write.0 < other.cache_write.0
            || self.output.0 < other.output.0
    }

    #[must_use]
    pub fn saturating_sub(self, other: Self) -> Self {
        self.zip(other, TranscriptTokenCount::saturating_sub)
    }

    /// Replaces `retracted`, a share these totals already hold, with `added`.
    #[must_use]
    fn replace_share(self, retracted: Self, added: Self) -> Self {
        let grown = added.zip(retracted, TranscriptTokenCount::saturating_sub);
        let shrunk = retracted.zip(added, TranscriptTokenCount::saturating_sub);
        self.saturating_add(grown)
            .zip(shrunk, TranscriptTokenCount::saturating_sub)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_trimmed_and_cut_at_a_character_boundary() {
        assert_eq!(TranscriptText::new("  hi \n").as_ref(), "hi");
        let long = "é".repeat(TRANSCRIPT_TEXT_BYTES_MAX);
        let text = TranscriptText::new(&long);
        assert!(text.as_ref().len() <= TRANSCRIPT_TEXT_BYTES_MAX);
        assert_eq!(text.as_ref().len(), TRANSCRIPT_TEXT_BYTES_MAX);
        let joined = text.join(&TranscriptText::new("more"));
        assert_eq!(joined, text);
        assert_eq!(
            TranscriptText::new("a")
                .join(&TranscriptText::new("b"))
                .as_ref(),
            "a\n\nb"
        );
    }

    #[test]
    fn truncating_keeps_short_texts_and_marks_cut_ones() {
        let text = TranscriptText::new("héllo world");
        assert_eq!(text.truncated_to_chars(20), text);
        assert_eq!(text.truncated_to_chars(11), text);
        assert_eq!(text.truncated_to_chars(6).as_ref(), "héllo…");
        assert_eq!(text.truncated_to_chars(0).as_ref(), "");
    }

    #[test]
    fn replacing_a_share_tracks_growth_and_shrinkage() {
        let tokens = |input, output| TranscriptTokens {
            input: TranscriptTokenCount::new(input),
            output: TranscriptTokenCount::new(output),
            ..TranscriptTokens::default()
        };
        assert_eq!(
            tokens(10, 10).replace_share(tokens(2, 2), tokens(2, 7)),
            tokens(10, 15)
        );
        assert_eq!(
            tokens(10, 10).replace_share(tokens(4, 4), tokens(1, 4)),
            tokens(7, 10)
        );
    }
}
