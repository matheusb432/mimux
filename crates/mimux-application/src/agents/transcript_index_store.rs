//! What the transcript index keeps: a cursor per file, each transcript's resumable digest and
//! turns, and the sessions, turns, and subagents it answers queries with.

use std::collections::HashMap;

use jiff::Timestamp;
use mimux_models::{
    ProjectPath,
    agents::{
        AgentHarness,
        transcripts::{
            TranscriptAccount, TranscriptDigestState, TranscriptSearchQuery, TranscriptSessionId,
            TranscriptSessionIdPrefix, TranscriptSessionRow, TranscriptSubagentRow, TranscriptText,
            TranscriptTextScope, TranscriptTimeRange, TranscriptTurn, TranscriptTurnIndex,
        },
    },
    claude_usage::ClaudeAccountName,
};
use mimux_wire::agents::transcript_line::{ClaudeSubagentMeta, CodexSessionIndexEntry};

use super::transcript_files::{TranscriptFileEntry, TranscriptFileIdentity, TranscriptFilePath};

/// How far the index read a file, which file that was, and the account it was read for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TranscriptFileCursor {
    pub identity: TranscriptFileIdentity,
    pub offset: u64,
    pub account: TranscriptAccount,
}

/// The session a transcript records and the session that started it, if one did.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TranscriptSessionLink {
    pub session: Option<TranscriptSessionId>,
    pub parent: Option<TranscriptSessionId>,
}

/// What one read of a transcript adds, which the store writes at once.
#[derive(Clone, Copy, Debug)]
pub struct TranscriptPass<'a> {
    pub file: &'a TranscriptFileEntry,
    /// The cursor after the lines read.
    pub offset: u64,
    pub link: &'a TranscriptSessionLink,
    /// Read once, as the file is first read; later passes keep what the first stored.
    pub subagent_meta: Option<&'a ClaudeSubagentMeta>,
    pub state: &'a TranscriptDigestState,
    pub completed_turns: &'a [TranscriptTurn],
    /// Unreadable lines among those read, added to the file's count.
    pub unreadable: u64,
}

/// What one read of a Codex session index adds.
#[derive(Clone, Copy, Debug)]
pub struct TranscriptSessionIndexPass<'a> {
    pub file: &'a TranscriptFileEntry,
    pub offset: u64,
    pub entries: &'a [CodexSessionIndexEntry],
    pub unreadable: u64,
}

/// A stored session, which orders sessions that share their latest activity.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TranscriptSessionKey(pub i64);

/// A stored turn, which orders turns that share their prompt time.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TranscriptTurnKey(pub i64);

/// A session row as the store holds it; the project it belongs to is resolved at query time.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredTranscriptSession {
    pub key: TranscriptSessionKey,
    pub row: TranscriptSessionRow,
}

/// Which sessions a query reads. Only sessions no other session started are listed. A list
/// keeps sessions whose span overlaps the time range, and a search the turns prompted in it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TranscriptSessionFilter {
    /// Sessions whose first working directory is this path, lies under it, or lies under its
    /// `.worktrees` sibling.
    pub project_path: Option<ProjectPath>,
    pub account: Option<ClaudeAccountName>,
    pub harness: Option<AgentHarness>,
    pub time_range: TranscriptTimeRange,
}

/// Where a page of sessions continues: after this one, in latest activity first order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TranscriptSessionCursor {
    pub last_at: Timestamp,
    pub key: TranscriptSessionKey,
}

#[derive(Clone, Copy, Debug)]
pub struct TranscriptTurnSearch<'a> {
    pub query: &'a TranscriptSearchQuery,
    pub scope: TranscriptTextScope,
    pub filter: &'a TranscriptSessionFilter,
}

/// Where a page of search hits continues: after this turn, in latest prompt first order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TranscriptHitCursor {
    pub prompt_at: Timestamp,
    pub key: TranscriptTurnKey,
}

/// A turn that matched, with the passages that matched marked between `«` and `»`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredTranscriptHit {
    pub key: TranscriptTurnKey,
    pub session: StoredTranscriptSession,
    pub turn: TranscriptTurnIndex,
    pub prompt_at: Timestamp,
    pub prompt_snippet: Option<TranscriptText>,
    pub answer_snippet: Option<TranscriptText>,
}

/// Each method is atomic: a write commits whole or not at all.
#[allow(async_fn_in_trait)]
pub trait TranscriptIndexStore: Send + Sync + 'static {
    async fn cursors(&self) -> anyhow::Result<HashMap<TranscriptFilePath, TranscriptFileCursor>>;

    /// Forgets the file: its cursor and everything read from it.
    async fn forget_file(&self, path: &TranscriptFilePath) -> anyhow::Result<()>;

    /// Moves the file and what was read from it to `account`, as when its home is renamed.
    async fn move_file_to_account(
        &self,
        path: &TranscriptFilePath,
        account: &TranscriptAccount,
    ) -> anyhow::Result<()>;

    /// Refreshes what the store plans queries with, after a pass that changed it.
    async fn optimize(&self) -> anyhow::Result<()>;

    async fn digest_state(
        &self,
        path: &TranscriptFilePath,
    ) -> anyhow::Result<Option<TranscriptDigestState>>;

    async fn save_transcript_pass(&self, pass: TranscriptPass<'_>) -> anyhow::Result<()>;

    async fn save_session_index_pass(
        &self,
        pass: TranscriptSessionIndexPass<'_>,
    ) -> anyhow::Result<()>;

    /// Sessions with activity, latest activity first, after `after`, at most `limit`.
    async fn sessions(
        &self,
        filter: &TranscriptSessionFilter,
        after: Option<TranscriptSessionCursor>,
        limit: usize,
    ) -> anyhow::Result<Vec<StoredTranscriptSession>>;

    /// Turns of listed sessions that match, latest prompt first, after `after`, at most `limit`.
    async fn search_turns(
        &self,
        search: TranscriptTurnSearch<'_>,
        after: Option<TranscriptHitCursor>,
        limit: usize,
    ) -> anyhow::Result<Vec<StoredTranscriptHit>>;

    /// Listed sessions whose ID starts with `prefix`, latest activity first, at most `limit`.
    async fn sessions_with_id_prefix(
        &self,
        prefix: &TranscriptSessionIdPrefix,
        limit: usize,
    ) -> anyhow::Result<Vec<StoredTranscriptSession>>;

    /// The session's turns from `from` on, the open turn included, at most `limit`.
    async fn session_turns(
        &self,
        session: TranscriptSessionKey,
        from: TranscriptTurnIndex,
        limit: u32,
    ) -> anyhow::Result<Vec<TranscriptTurn>>;

    /// The subagents the session started, earliest first, at most `limit`.
    async fn subagents(
        &self,
        session: &TranscriptSessionId,
        harness: AgentHarness,
        limit: usize,
    ) -> anyhow::Result<Vec<TranscriptSubagentRow>>;
}
