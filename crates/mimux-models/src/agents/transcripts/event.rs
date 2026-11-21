use jiff::Timestamp;

use super::{
    TranscriptLabel, TranscriptMessageId, TranscriptOrdinal, TranscriptSessionId, TranscriptText,
    TranscriptTokens,
};
use crate::agents::AgentWorkingDirectory;

/// What one transcript line says, in the harness-neutral terms a digest counts.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TranscriptLine {
    /// The record's position, for harnesses that number their records.
    pub ordinal: Option<TranscriptOrdinal>,
    pub events: Vec<TranscriptEvent>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TranscriptEvent {
    Session(TranscriptFacts),
    Title(TranscriptTitle),
    /// A prompt the owner typed, rather than one a harness injected.
    Prompt {
        at: Timestamp,
        text: TranscriptText,
    },
    /// A model response or one part of it; Claude Code writes one record per content block, each
    /// repeating the response's ID.
    AssistantMessage {
        at: Timestamp,
        message_id: Option<TranscriptMessageId>,
        text: Option<TranscriptText>,
    },
    /// Token use the harness reported, which the digest's [`TranscriptTokenAccounting`] reads
    /// either per response or as a running total.
    ///
    /// [`TranscriptTokenAccounting`]: super::TranscriptTokenAccounting
    TokenUsage {
        at: Timestamp,
        message_id: Option<TranscriptMessageId>,
        tokens: TranscriptTokens,
    },
    ToolCall {
        at: Timestamp,
    },
    ToolFailure {
        at: Timestamp,
    },
    /// A failed model call the harness retries.
    ApiRetry {
        at: Timestamp,
    },
    /// A model call that failed for good and ended the response.
    ApiError {
        at: Timestamp,
    },
    /// The owner stopped the agent mid-turn.
    Interrupt {
        at: Timestamp,
    },
    Compaction {
        at: Timestamp,
    },
    /// The harness closed the turn, with its final answer when it names one.
    TurnEnd {
        at: Timestamp,
        final_answer: Option<TranscriptText>,
    },
    /// Any other record of the agent working, which moves the turn's end.
    Activity {
        at: Timestamp,
    },
}

impl TranscriptEvent {
    #[must_use]
    pub const fn at(&self) -> Option<Timestamp> {
        match self {
            Self::Session(_) | Self::Title(_) => None,
            Self::Prompt { at, .. }
            | Self::AssistantMessage { at, .. }
            | Self::TokenUsage { at, .. }
            | Self::ToolCall { at }
            | Self::ToolFailure { at }
            | Self::ApiRetry { at }
            | Self::ApiError { at }
            | Self::Interrupt { at }
            | Self::Compaction { at }
            | Self::TurnEnd { at, .. }
            | Self::Activity { at } => Some(*at),
        }
    }
}

/// Session facts one record names; a digest keeps the first of each, and the latest model.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TranscriptFacts {
    pub session_id: Option<TranscriptSessionId>,
    /// The session that started this one as a subagent.
    pub parent_session_id: Option<TranscriptSessionId>,
    pub cwd: Option<AgentWorkingDirectory>,
    pub git_branch: Option<TranscriptLabel>,
    pub harness_version: Option<TranscriptLabel>,
    pub model: Option<TranscriptLabel>,
    /// Records before this ordinal replay the parent session's history into a subagent's
    /// transcript, so the digest skips them.
    pub inherited_history_end: Option<TranscriptOrdinal>,
}

/// Where a title comes from, in ascending priority.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum TranscriptTitleSource {
    /// A harness summarised the conversation.
    Generated,
    /// The agent's name, as Claude Code's `agent-name` sets it.
    AgentName,
    /// The owner named the session, or the harness's session index does.
    Custom,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct TranscriptTitle {
    pub text: TranscriptLabel,
    pub source: TranscriptTitleSource,
}
