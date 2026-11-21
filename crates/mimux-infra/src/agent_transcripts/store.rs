use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::LazyLock,
    time::Duration,
};

use anyhow::Context as _;
use jiff::Timestamp;
use mimux_application::agents::{
    transcript_files::{TranscriptFileEntry, TranscriptFileIdentity, TranscriptFilePath},
    transcript_index_store::{
        StoredTranscriptHit, StoredTranscriptSession, TranscriptFileCursor, TranscriptHitCursor,
        TranscriptIndexStore, TranscriptPass, TranscriptSessionCursor, TranscriptSessionFilter,
        TranscriptSessionIndexPass, TranscriptSessionKey, TranscriptTurnKey, TranscriptTurnSearch,
    },
};
use mimux_models::{
    agents::{
        AgentHarness, AgentSubagentType, AgentWorkingDirectory,
        transcripts::{
            TranscriptAccount, TranscriptCounts, TranscriptDigestState, TranscriptFacts,
            TranscriptLabel, TranscriptMessageId, TranscriptOrdinal, TranscriptSearchQuery,
            TranscriptSearchTerm, TranscriptSessionId, TranscriptSessionIdPrefix,
            TranscriptSessionRow, TranscriptSubagentRow, TranscriptSubagentTotals, TranscriptText,
            TranscriptTextScope, TranscriptTimeRange, TranscriptTitle, TranscriptTitleSource,
            TranscriptTokenCount, TranscriptTokenLedger, TranscriptTokens, TranscriptTurn,
            TranscriptTurnIndex,
        },
    },
    claude_usage::ClaudeAccountName,
};
use sqlx::{
    AssertSqlSafe, QueryBuilder, Row as _, Sqlite, SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteRow},
};

/// The schema this build writes; a database at another version is rebuilt from the
/// transcripts, which it only caches.
const SCHEMA_VERSION: i64 = 2;
const CONNECTIONS_MAX: u32 = 4;
const DATABASE_WAIT_MAX: Duration = Duration::from_secs(5);
/// Bounds how deep subagents of subagents add to a session's totals.
const SUBAGENT_DEPTH_MAX: i64 = 4;
const SNIPPET_TOKENS: i64 = 24;
const SNIPPET_MATCH_START: char = '\u{1}';
const SNIPPET_MATCH_END: char = '\u{2}';
const SNIPPET_MATCH_START_SHOWN: &str = "«";
const SNIPPET_MATCH_END_SHOWN: &str = "»";
const HARNESS_CLAUDE: &str = "claude";
const HARNESS_CODEX: &str = "codex";
const ACCOUNTING_PER_MESSAGE: &str = "per_message";
const ACCOUNTING_CUMULATIVE: &str = "cumulative";

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS transcript_file (
    file_id INTEGER PRIMARY KEY,
    path TEXT NOT NULL UNIQUE,
    harness TEXT NOT NULL CHECK (harness IN ('claude', 'codex')),
    account TEXT NOT NULL,
    inode INTEGER NOT NULL,
    read_offset INTEGER NOT NULL CHECK (read_offset >= 0),
    unreadable_lines INTEGER NOT NULL DEFAULT 0
) STRICT;

CREATE TABLE IF NOT EXISTS transcript_session (
    file_id INTEGER PRIMARY KEY REFERENCES transcript_file (file_id) ON DELETE CASCADE,
    harness TEXT NOT NULL CHECK (harness IN ('claude', 'codex')),
    account TEXT NOT NULL,
    session_id TEXT,
    parent_session_id TEXT,
    subagent_type TEXT,
    subagent_description TEXT,
    facts_session_id TEXT,
    facts_parent_session_id TEXT,
    cwd TEXT,
    git_branch TEXT,
    harness_version TEXT,
    model TEXT,
    inherited_history_end INTEGER,
    title TEXT,
    title_source INTEGER,
    started_at_us INTEGER,
    last_at_us INTEGER,
    turns_completed INTEGER NOT NULL,
    active_completed_us INTEGER NOT NULL,
    waiting_us INTEGER NOT NULL,
    token_accounting TEXT NOT NULL CHECK (token_accounting IN ('per_message', 'cumulative')),
    tokens_input INTEGER NOT NULL,
    tokens_cache_read INTEGER NOT NULL,
    tokens_cache_write INTEGER NOT NULL,
    tokens_output INTEGER NOT NULL,
    tokens_base_input INTEGER NOT NULL,
    tokens_base_cache_read INTEGER NOT NULL,
    tokens_base_cache_write INTEGER NOT NULL,
    tokens_base_output INTEGER NOT NULL,
    last_message_id TEXT,
    last_message_input INTEGER,
    last_message_cache_read INTEGER,
    last_message_cache_write INTEGER,
    last_message_output INTEGER,
    tool_calls INTEGER NOT NULL,
    tool_failures INTEGER NOT NULL,
    api_retries INTEGER NOT NULL,
    api_errors INTEGER NOT NULL,
    interrupts INTEGER NOT NULL,
    compactions INTEGER NOT NULL
) STRICT;

CREATE INDEX IF NOT EXISTS transcript_session_by_last_at
    ON transcript_session (last_at_us DESC, file_id DESC)
    WHERE parent_session_id IS NULL;
CREATE INDEX IF NOT EXISTS transcript_session_by_session_id ON transcript_session (session_id);
CREATE INDEX IF NOT EXISTS transcript_session_by_parent ON transcript_session (parent_session_id)
    WHERE parent_session_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS transcript_turn (
    turn_id INTEGER PRIMARY KEY,
    file_id INTEGER NOT NULL REFERENCES transcript_file (file_id) ON DELETE CASCADE,
    turn_index INTEGER NOT NULL,
    prompt_at_us INTEGER NOT NULL,
    end_at_us INTEGER NOT NULL,
    waiting_before_us INTEGER NOT NULL,
    prompt TEXT NOT NULL,
    answer TEXT,
    answer_message_id TEXT,
    tool_calls INTEGER NOT NULL,
    tool_failures INTEGER NOT NULL,
    tokens_input INTEGER NOT NULL,
    tokens_cache_read INTEGER NOT NULL,
    tokens_cache_write INTEGER NOT NULL,
    tokens_output INTEGER NOT NULL,
    is_open INTEGER NOT NULL CHECK (is_open IN (0, 1)),
    UNIQUE (file_id, turn_index)
) STRICT;

CREATE INDEX IF NOT EXISTS transcript_turn_by_prompt_at
    ON transcript_turn (prompt_at_us DESC, turn_id DESC);
CREATE INDEX IF NOT EXISTS transcript_turn_open ON transcript_turn (file_id) WHERE is_open = 1;

CREATE VIRTUAL TABLE IF NOT EXISTS transcript_turn_text USING fts5 (
    prompt,
    answer,
    content = 'transcript_turn',
    content_rowid = 'turn_id',
    tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TRIGGER IF NOT EXISTS transcript_turn_text_inserted AFTER INSERT ON transcript_turn BEGIN
    INSERT INTO transcript_turn_text (rowid, prompt, answer)
        VALUES (new.turn_id, new.prompt, new.answer);
END;
CREATE TRIGGER IF NOT EXISTS transcript_turn_text_deleted AFTER DELETE ON transcript_turn BEGIN
    INSERT INTO transcript_turn_text (transcript_turn_text, rowid, prompt, answer)
        VALUES ('delete', old.turn_id, old.prompt, old.answer);
END;
CREATE TRIGGER IF NOT EXISTS transcript_turn_text_updated AFTER UPDATE ON transcript_turn BEGIN
    INSERT INTO transcript_turn_text (transcript_turn_text, rowid, prompt, answer)
        VALUES ('delete', old.turn_id, old.prompt, old.answer);
    INSERT INTO transcript_turn_text (rowid, prompt, answer)
        VALUES (new.turn_id, new.prompt, new.answer);
END;

CREATE TABLE IF NOT EXISTS transcript_index_title (
    session_id TEXT PRIMARY KEY,
    file_id INTEGER NOT NULL REFERENCES transcript_file (file_id) ON DELETE CASCADE,
    title TEXT NOT NULL
) STRICT;
";

const SESSION_COLUMNS: [&str; 41] = [
    "file_id",
    "harness",
    "account",
    "session_id",
    "parent_session_id",
    "subagent_type",
    "subagent_description",
    "facts_session_id",
    "facts_parent_session_id",
    "cwd",
    "git_branch",
    "harness_version",
    "model",
    "inherited_history_end",
    "title",
    "title_source",
    "started_at_us",
    "last_at_us",
    "turns_completed",
    "active_completed_us",
    "waiting_us",
    "token_accounting",
    "tokens_input",
    "tokens_cache_read",
    "tokens_cache_write",
    "tokens_output",
    "tokens_base_input",
    "tokens_base_cache_read",
    "tokens_base_cache_write",
    "tokens_base_output",
    "last_message_id",
    "last_message_input",
    "last_message_cache_read",
    "last_message_cache_write",
    "last_message_output",
    "tool_calls",
    "tool_failures",
    "api_retries",
    "api_errors",
    "interrupts",
    "compactions",
];

/// Columns a later pass keeps when it has nothing to say about them.
const SESSION_COLUMNS_KEPT: [&str; 2] = ["subagent_type", "subagent_description"];

static SESSION_UPSERT: LazyLock<String> = LazyLock::new(|| {
    let placeholders = (1..=SESSION_COLUMNS.len())
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let updates = SESSION_COLUMNS[1..]
        .iter()
        .map(|column| {
            if SESSION_COLUMNS_KEPT.contains(column) {
                format!("{column} = COALESCE(excluded.{column}, transcript_session.{column})")
            } else {
                format!("{column} = excluded.{column}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "INSERT INTO transcript_session ({}) VALUES ({placeholders}) \
         ON CONFLICT (file_id) DO UPDATE SET {updates}",
        SESSION_COLUMNS.join(", ")
    )
});

const TURN_UPSERT: &str = "INSERT INTO transcript_turn (file_id, turn_index, prompt_at_us, \
    end_at_us, waiting_before_us, prompt, answer, answer_message_id, tool_calls, tool_failures, \
    tokens_input, tokens_cache_read, tokens_cache_write, tokens_output, is_open) \
    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15) \
    ON CONFLICT (file_id, turn_index) DO UPDATE SET prompt_at_us = excluded.prompt_at_us, \
    end_at_us = excluded.end_at_us, waiting_before_us = excluded.waiting_before_us, \
    prompt = excluded.prompt, answer = excluded.answer, \
    answer_message_id = excluded.answer_message_id, tool_calls = excluded.tool_calls, \
    tool_failures = excluded.tool_failures, tokens_input = excluded.tokens_input, \
    tokens_cache_read = excluded.tokens_cache_read, \
    tokens_cache_write = excluded.tokens_cache_write, tokens_output = excluded.tokens_output, \
    is_open = excluded.is_open";

const TURN_COLUMNS: &str = "turn_index, prompt_at_us, end_at_us, waiting_before_us, prompt, \
    answer, answer_message_id, tool_calls, tool_failures, tokens_input, tokens_cache_read, \
    tokens_cache_write, tokens_output";

/// A session row's columns, as [`decode_session`] reads them.
const SESSION_ROW_COLUMNS: &str = "s.file_id, s.harness, s.account, s.session_id, s.cwd, \
    s.git_branch, COALESCE(it.title, s.title) AS title, s.model, s.started_at_us, s.last_at_us, \
    s.turns_completed + (o.turn_id IS NOT NULL) AS turns, \
    s.active_completed_us + COALESCE(o.end_at_us - o.prompt_at_us, 0) AS active_us, \
    s.waiting_us, s.tokens_input, s.tokens_cache_read, s.tokens_cache_write, s.tokens_output, \
    s.tool_calls, s.tool_failures, s.api_retries, s.api_errors, s.interrupts, s.compactions";

/// Joins each session to its open turn and the title a Codex session index gives it.
const SESSION_JOINS: &str = " LEFT JOIN transcript_turn o ON o.file_id = s.file_id AND o.is_open = 1 \
    LEFT JOIN transcript_index_title it ON it.session_id = s.session_id AND s.harness = 'codex'";

/// Sessions lists show: those no other session started, with activity.
const LISTED_SESSIONS: &str = " WHERE s.parent_session_id IS NULL AND s.session_id IS NOT NULL \
    AND s.last_at_us IS NOT NULL";

/// The transcript index's SQLite cache database.
#[derive(Clone, Debug)]
pub struct SqliteTranscriptIndex {
    pool: SqlitePool,
}

impl SqliteTranscriptIndex {
    /// Opens or creates the database at `path`, rebuilding it empty when an earlier build
    /// wrote another schema.
    pub async fn open(path: &Path) -> anyhow::Result<Self> {
        if let Some(directory) = path.parent() {
            std::fs::create_dir_all(directory)
                .with_context(|| format!("creating {}", directory.display()))?;
        }
        let mut pool = connect(path).await?;
        let version: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&pool)
            .await
            .context("reading the transcript index's schema version")?;
        if version != 0 && version != SCHEMA_VERSION {
            pool.close().await;
            remove_database(path)?;
            pool = connect(path).await?;
        }
        let mut transaction = pool.begin().await?;
        sqlx::raw_sql(SCHEMA)
            .execute(&mut *transaction)
            .await
            .context("creating the transcript index's schema")?;
        sqlx::raw_sql(AssertSqlSafe(format!(
            "PRAGMA user_version = {SCHEMA_VERSION}"
        )))
        .execute(&mut *transaction)
        .await
        .context("recording the transcript index's schema version")?;
        transaction.commit().await?;
        Ok(Self { pool })
    }

    pub async fn close(&self) {
        self.pool.close().await;
    }
}

async fn connect(path: &Path) -> anyhow::Result<SqlitePool> {
    SqlitePoolOptions::new()
        .max_connections(CONNECTIONS_MAX)
        .acquire_timeout(DATABASE_WAIT_MAX)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(path)
                .create_if_missing(true)
                .foreign_keys(true)
                .busy_timeout(DATABASE_WAIT_MAX)
                .journal_mode(SqliteJournalMode::Wal),
        )
        .await
        .with_context(|| format!("opening the transcript index at {}", path.display()))
}

fn remove_database(path: &Path) -> anyhow::Result<()> {
    for suffix in ["", "-wal", "-shm"] {
        let mut file = path.as_os_str().to_owned();
        file.push(suffix);
        match std::fs::remove_file(PathBuf::from(&file)) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| {
                    format!("removing the outdated transcript index {}", file.display())
                });
            }
        }
    }
    Ok(())
}

impl TranscriptIndexStore for SqliteTranscriptIndex {
    async fn cursors(&self) -> anyhow::Result<HashMap<TranscriptFilePath, TranscriptFileCursor>> {
        let rows =
            sqlx::query("SELECT path, harness, account, inode, read_offset FROM transcript_file")
                .fetch_all(&self.pool)
                .await
                .context("reading the transcript cursors")?;
        rows.iter()
            .map(|row| {
                let path =
                    TranscriptFilePath::try_new(PathBuf::from(row.try_get::<String, _>("path")?))?;
                Ok((
                    path,
                    TranscriptFileCursor {
                        identity: TranscriptFileIdentity {
                            inode: from_bits(row.try_get("inode")?),
                        },
                        offset: unsigned(row.try_get("read_offset")?),
                        account: TranscriptAccount {
                            harness: decode_harness(&row.try_get::<String, _>("harness")?)?,
                            name: ClaudeAccountName::try_new(row.try_get("account")?)?,
                        },
                    },
                ))
            })
            .collect()
    }

    async fn forget_file(&self, path: &TranscriptFilePath) -> anyhow::Result<()> {
        let mut transaction = self.pool.begin().await?;
        let file_id: Option<i64> =
            sqlx::query_scalar("SELECT file_id FROM transcript_file WHERE path = ?1")
                .bind(path.as_str())
                .fetch_optional(&mut *transaction)
                .await?;
        if let Some(file_id) = file_id {
            for table in [
                "transcript_turn",
                "transcript_session",
                "transcript_index_title",
                "transcript_file",
            ] {
                sqlx::query(AssertSqlSafe(format!(
                    "DELETE FROM {table} WHERE file_id = ?1"
                )))
                .bind(file_id)
                .execute(&mut *transaction)
                .await
                .with_context(|| format!("forgetting {} in {table}", path.as_str()))?;
            }
        }
        transaction.commit().await?;
        Ok(())
    }

    async fn move_file_to_account(
        &self,
        path: &TranscriptFilePath,
        account: &TranscriptAccount,
    ) -> anyhow::Result<()> {
        let mut transaction = self.pool.begin().await?;
        let file_id: Option<i64> = sqlx::query_scalar(
            "UPDATE transcript_file SET harness = ?2, account = ?3 WHERE path = ?1 \
             RETURNING file_id",
        )
        .bind(path.as_str())
        .bind(harness_text(account.harness))
        .bind(account.name.as_ref())
        .fetch_optional(&mut *transaction)
        .await
        .with_context(|| format!("moving {} to its account", path.as_str()))?;
        if let Some(file_id) = file_id {
            sqlx::query(
                "UPDATE transcript_session SET harness = ?2, account = ?3 WHERE file_id = ?1",
            )
            .bind(file_id)
            .bind(harness_text(account.harness))
            .bind(account.name.as_ref())
            .execute(&mut *transaction)
            .await
            .with_context(|| format!("moving {}'s session to its account", path.as_str()))?;
        }
        transaction.commit().await?;
        Ok(())
    }

    async fn optimize(&self) -> anyhow::Result<()> {
        // 0x10002 analyzes every table whose statistics are missing or stale, not only those
        // this connection queried.
        sqlx::raw_sql("PRAGMA optimize = 0x10002")
            .execute(&self.pool)
            .await
            .context("refreshing the transcript index's statistics")?;
        Ok(())
    }

    async fn digest_state(
        &self,
        path: &TranscriptFilePath,
    ) -> anyhow::Result<Option<TranscriptDigestState>> {
        let mut transaction = self.pool.begin().await?;
        let row = sqlx::query(
            "SELECT s.* FROM transcript_session s \
             JOIN transcript_file f ON f.file_id = s.file_id WHERE f.path = ?1",
        )
        .bind(path.as_str())
        .fetch_optional(&mut *transaction)
        .await
        .context("reading a transcript's digest")?;
        let Some(row) = row else {
            return Ok(None);
        };
        let file_id: i64 = row.try_get("file_id")?;
        let open_turn = sqlx::query(AssertSqlSafe(format!(
            "SELECT {TURN_COLUMNS} FROM transcript_turn WHERE file_id = ?1 AND is_open = 1 \
             ORDER BY turn_index DESC LIMIT 1"
        )))
        .bind(file_id)
        .fetch_optional(&mut *transaction)
        .await
        .context("reading a transcript's open turn")?
        .map(|row| decode_turn(&row))
        .transpose()?;
        transaction.rollback().await?;
        decode_state(&row, open_turn).map(Some)
    }

    async fn save_transcript_pass(&self, pass: TranscriptPass<'_>) -> anyhow::Result<()> {
        let mut transaction = self.pool.begin().await?;
        let file_id =
            upsert_file(pass.file, pass.offset, pass.unreadable, &mut transaction).await?;
        let state = pass.state;
        let facts = &state.facts;
        let meta = pass.subagent_meta;
        let totals = state.tokens.totals();
        let (accounting, base, last_message) = match &state.tokens {
            TranscriptTokenLedger::PerMessage { last_message, .. } => (
                ACCOUNTING_PER_MESSAGE,
                TranscriptTokens::ZERO,
                last_message.as_ref(),
            ),
            TranscriptTokenLedger::Cumulative { base, .. } => (ACCOUNTING_CUMULATIVE, *base, None),
        };
        let last_tokens = last_message.map(|(_, tokens)| *tokens);
        sqlx::query(AssertSqlSafe(SESSION_UPSERT.as_str()))
            .bind(file_id)
            .bind(harness_text(pass.file.account.harness))
            .bind(pass.file.account.name.as_ref())
            .bind(pass.link.session.as_ref().map(AsRef::as_ref))
            .bind(pass.link.parent.as_ref().map(AsRef::as_ref))
            .bind(
                meta.and_then(|meta| meta.agent_type.as_ref())
                    .map(AsRef::as_ref),
            )
            .bind(
                meta.and_then(|meta| meta.description.as_ref())
                    .map(AsRef::as_ref),
            )
            .bind(facts.session_id.as_ref().map(AsRef::as_ref))
            .bind(facts.parent_session_id.as_ref().map(AsRef::as_ref))
            .bind(facts.cwd.as_ref().map(AsRef::as_ref))
            .bind(facts.git_branch.as_ref().map(AsRef::as_ref))
            .bind(facts.harness_version.as_ref().map(AsRef::as_ref))
            .bind(facts.model.as_ref().map(AsRef::as_ref))
            .bind(facts.inherited_history_end.map(|end| signed(end.get())))
            .bind(state.title.as_ref().map(|title| title.text.as_ref()))
            .bind(
                state
                    .title
                    .as_ref()
                    .map(|title| title_source_code(title.source)),
            )
            .bind(state.started_at.map(Timestamp::as_microsecond))
            .bind(state.last_at.map(Timestamp::as_microsecond))
            .bind(i64::from(state.turns_completed))
            .bind(micros(state.active_completed))
            .bind(micros(state.waiting))
            .bind(accounting)
            .bind(signed(totals.input.get()))
            .bind(signed(totals.cache_read.get()))
            .bind(signed(totals.cache_write.get()))
            .bind(signed(totals.output.get()))
            .bind(signed(base.input.get()))
            .bind(signed(base.cache_read.get()))
            .bind(signed(base.cache_write.get()))
            .bind(signed(base.output.get()))
            .bind(last_message.map(|(id, _)| id.as_ref()))
            .bind(last_tokens.map(|tokens| signed(tokens.input.get())))
            .bind(last_tokens.map(|tokens| signed(tokens.cache_read.get())))
            .bind(last_tokens.map(|tokens| signed(tokens.cache_write.get())))
            .bind(last_tokens.map(|tokens| signed(tokens.output.get())))
            .bind(signed(state.counts.tool_calls))
            .bind(signed(state.counts.tool_failures))
            .bind(signed(state.counts.api_retries))
            .bind(signed(state.counts.api_errors))
            .bind(signed(state.counts.interrupts))
            .bind(signed(state.counts.compactions))
            .execute(&mut *transaction)
            .await
            .context("storing a transcript's digest")?;
        save_turns(
            file_id,
            pass.completed_turns,
            state.open_turn.as_ref(),
            &mut transaction,
        )
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    async fn save_session_index_pass(
        &self,
        pass: TranscriptSessionIndexPass<'_>,
    ) -> anyhow::Result<()> {
        let mut transaction = self.pool.begin().await?;
        let file_id =
            upsert_file(pass.file, pass.offset, pass.unreadable, &mut transaction).await?;
        for entry in pass.entries {
            let Some(title) = &entry.title else {
                continue;
            };
            sqlx::query(
                "INSERT INTO transcript_index_title (session_id, file_id, title) \
                 VALUES (?1, ?2, ?3) ON CONFLICT (session_id) DO UPDATE SET \
                 file_id = excluded.file_id, title = excluded.title",
            )
            .bind(entry.session_id.as_ref())
            .bind(file_id)
            .bind(title.text.as_ref())
            .execute(&mut *transaction)
            .await
            .context("storing a session index title")?;
        }
        transaction.commit().await?;
        Ok(())
    }

    async fn sessions(
        &self,
        filter: &TranscriptSessionFilter,
        after: Option<TranscriptSessionCursor>,
        limit: usize,
    ) -> anyhow::Result<Vec<StoredTranscriptSession>> {
        let mut query = QueryBuilder::<Sqlite>::new(format!(
            "SELECT {SESSION_ROW_COLUMNS} FROM transcript_session s{SESSION_JOINS}{LISTED_SESSIONS}"
        ));
        push_session_scope(&mut query, filter);
        push_session_span(&mut query, &filter.time_range);
        if let Some(after) = after {
            query
                .push(" AND (s.last_at_us, s.file_id) < (")
                .push_bind(after.last_at.as_microsecond())
                .push(", ")
                .push_bind(after.key.0)
                .push(")");
        }
        query
            .push(" ORDER BY s.last_at_us DESC, s.file_id DESC LIMIT ")
            .push_bind(limit_bind(limit));
        let mut transaction = self.pool.begin().await?;
        let rows = query
            .build()
            .fetch_all(&mut *transaction)
            .await
            .context("listing transcript sessions")?;
        let mut sessions = rows
            .iter()
            .map(decode_session)
            .collect::<anyhow::Result<Vec<_>>>()?;
        add_subagent_totals(&mut sessions, &mut transaction).await?;
        transaction.rollback().await?;
        Ok(sessions)
    }

    async fn search_turns(
        &self,
        search: TranscriptTurnSearch<'_>,
        after: Option<TranscriptHitCursor>,
        limit: usize,
    ) -> anyhow::Result<Vec<StoredTranscriptHit>> {
        let snippet = |column: usize, searched: bool| {
            if searched {
                format!(
                    "snippet(transcript_turn_text, {column}, char(1), char(2), '…', {SNIPPET_TOKENS})"
                )
            } else {
                "NULL".to_owned()
            }
        };
        let prompts = search.scope != TranscriptTextScope::Answers;
        let answers = search.scope != TranscriptTextScope::Prompts;
        let fts = fts_match(search.query, search.scope);
        // The page's turns are picked first, so snippets and session figures are computed only
        // for the turns it returns; the cross join makes the planner look each one up by rowid
        // instead of running the full-text query again over every match.
        let mut query = QueryBuilder::<Sqlite>::new(format!(
            "WITH page AS (SELECT t.turn_id FROM transcript_turn_text \
             JOIN transcript_turn t ON t.turn_id = transcript_turn_text.rowid \
             JOIN transcript_session s ON s.file_id = t.file_id{LISTED_SESSIONS} \
             AND transcript_turn_text MATCH "
        ));
        query.push_bind(fts.clone());
        push_session_scope(&mut query, search.filter);
        push_prompt_time(&mut query, &search.filter.time_range);
        if let Some(after) = after {
            query
                .push(" AND (t.prompt_at_us, t.turn_id) < (")
                .push_bind(after.prompt_at.as_microsecond())
                .push(", ")
                .push_bind(after.key.0)
                .push(")");
        }
        query
            .push(" ORDER BY t.prompt_at_us DESC, t.turn_id DESC LIMIT ")
            .push_bind(limit_bind(limit))
            .push(format!(
                ") SELECT t.turn_id, t.turn_index, t.prompt_at_us, {} AS prompt_snippet, \
                 {} AS answer_snippet, {SESSION_ROW_COLUMNS} FROM page \
                 CROSS JOIN transcript_turn_text ON transcript_turn_text.rowid = page.turn_id \
                 JOIN transcript_turn t ON t.turn_id = page.turn_id \
                 JOIN transcript_session s ON s.file_id = t.file_id{SESSION_JOINS} \
                 WHERE transcript_turn_text MATCH ",
                snippet(0, prompts),
                snippet(1, answers),
            ))
            .push_bind(fts)
            .push(" ORDER BY t.prompt_at_us DESC, t.turn_id DESC");
        let mut transaction = self.pool.begin().await?;
        let rows = query
            .build()
            .fetch_all(&mut *transaction)
            .await
            .context("searching transcript turns")?;
        let mut sessions = rows
            .iter()
            .map(decode_session)
            .collect::<anyhow::Result<Vec<_>>>()?;
        add_subagent_totals(&mut sessions, &mut transaction).await?;
        transaction.rollback().await?;
        rows.iter()
            .zip(sessions)
            .map(|(row, session)| {
                Ok(StoredTranscriptHit {
                    key: TranscriptTurnKey(row.try_get("turn_id")?),
                    session,
                    turn: turn_index(row.try_get("turn_index")?),
                    prompt_at: timestamp(row.try_get("prompt_at_us")?)?,
                    prompt_snippet: snippet_text(row.try_get("prompt_snippet")?),
                    answer_snippet: snippet_text(row.try_get("answer_snippet")?),
                })
            })
            .collect()
    }

    async fn sessions_with_id_prefix(
        &self,
        prefix: &TranscriptSessionIdPrefix,
        limit: usize,
    ) -> anyhow::Result<Vec<StoredTranscriptSession>> {
        let mut transaction = self.pool.begin().await?;
        // Session IDs hold no GLOB wildcard, so the prefix matches only as text.
        let rows = sqlx::query(AssertSqlSafe(format!(
            "SELECT {SESSION_ROW_COLUMNS} FROM transcript_session s{SESSION_JOINS}\
             {LISTED_SESSIONS} AND s.session_id GLOB ?1 \
             ORDER BY s.last_at_us DESC, s.file_id DESC LIMIT ?2"
        )))
        .bind(format!("{prefix}*"))
        .bind(limit_bind(limit))
        .fetch_all(&mut *transaction)
        .await
        .context("finding transcript sessions by ID")?;
        let mut sessions = rows
            .iter()
            .map(decode_session)
            .collect::<anyhow::Result<Vec<_>>>()?;
        add_subagent_totals(&mut sessions, &mut transaction).await?;
        transaction.rollback().await?;
        Ok(sessions)
    }

    async fn session_turns(
        &self,
        session: TranscriptSessionKey,
        from: TranscriptTurnIndex,
        limit: u32,
    ) -> anyhow::Result<Vec<TranscriptTurn>> {
        let rows = sqlx::query(AssertSqlSafe(format!(
            "SELECT {TURN_COLUMNS} FROM transcript_turn WHERE file_id = ?1 AND turn_index >= ?2 \
             ORDER BY turn_index LIMIT ?3"
        )))
        .bind(session.0)
        .bind(i64::from(from.get()))
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .context("reading a session's turns")?;
        rows.iter().map(decode_turn).collect()
    }

    async fn subagents(
        &self,
        session: &TranscriptSessionId,
        harness: AgentHarness,
        limit: usize,
    ) -> anyhow::Result<Vec<TranscriptSubagentRow>> {
        let rows = sqlx::query(
            "SELECT s.session_id, s.subagent_type, s.subagent_description, s.model, \
             s.started_at_us, s.last_at_us, s.turns_completed + (o.turn_id IS NOT NULL) AS turns, \
             s.active_completed_us + COALESCE(o.end_at_us - o.prompt_at_us, 0) AS active_us, \
             s.tokens_input, s.tokens_cache_read, s.tokens_cache_write, s.tokens_output, \
             s.tool_calls, s.tool_failures, s.api_retries, s.api_errors, s.interrupts, \
             s.compactions FROM transcript_session s \
             LEFT JOIN transcript_turn o ON o.file_id = s.file_id AND o.is_open = 1 \
             WHERE s.parent_session_id = ?1 AND s.harness = ?2 AND s.session_id IS NOT NULL \
             ORDER BY s.started_at_us, s.file_id LIMIT ?3",
        )
        .bind(session.as_ref())
        .bind(harness_text(harness))
        .bind(limit_bind(limit))
        .fetch_all(&self.pool)
        .await
        .context("reading a session's subagents")?;
        rows.iter()
            .map(|row| {
                Ok(TranscriptSubagentRow {
                    id: TranscriptSessionId::try_new(row.try_get("session_id")?)?,
                    agent_type: row
                        .try_get::<Option<String>, _>("subagent_type")?
                        .and_then(|text| AgentSubagentType::from_text(&text)),
                    description: label(row.try_get("subagent_description")?),
                    model: label(row.try_get("model")?),
                    started_at: optional_timestamp(row.try_get("started_at_us")?)?,
                    last_at: optional_timestamp(row.try_get("last_at_us")?)?,
                    turns: turn_count(row.try_get("turns")?),
                    active: duration(row.try_get("active_us")?),
                    tokens: decode_tokens(row, "tokens_")?,
                    counts: decode_counts(row)?,
                })
            })
            .collect()
    }
}

/// Stores the completed turns and replaces the open one.
async fn save_turns(
    file_id: i64,
    completed_turns: &[TranscriptTurn],
    open_turn: Option<&TranscriptTurn>,
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM transcript_turn WHERE file_id = ?1 AND is_open = 1")
        .bind(file_id)
        .execute(&mut **transaction)
        .await?;
    let turns = completed_turns
        .iter()
        .map(|turn| (turn, false))
        .chain(open_turn.map(|turn| (turn, true)));
    for (turn, open) in turns {
        sqlx::query(TURN_UPSERT)
            .bind(file_id)
            .bind(i64::from(turn.index.get()))
            .bind(turn.prompt_at.as_microsecond())
            .bind(turn.end_at.as_microsecond())
            .bind(micros(turn.waiting_before))
            .bind(turn.prompt.as_ref())
            .bind(turn.answer.as_ref().map(AsRef::as_ref))
            .bind(turn.answer_message_id.as_ref().map(AsRef::as_ref))
            .bind(signed(turn.tool_calls))
            .bind(signed(turn.tool_failures))
            .bind(signed(turn.tokens.input.get()))
            .bind(signed(turn.tokens.cache_read.get()))
            .bind(signed(turn.tokens.cache_write.get()))
            .bind(signed(turn.tokens.output.get()))
            .bind(i64::from(open))
            .execute(&mut **transaction)
            .await
            .context("storing a transcript's turn")?;
    }
    Ok(())
}

async fn upsert_file(
    file: &TranscriptFileEntry,
    offset: u64,
    unreadable: u64,
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
) -> anyhow::Result<i64> {
    sqlx::query_scalar(
        "INSERT INTO transcript_file (path, harness, account, inode, read_offset, \
         unreadable_lines) VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         ON CONFLICT (path) DO UPDATE SET harness = excluded.harness, \
         account = excluded.account, inode = excluded.inode, \
         read_offset = excluded.read_offset, \
         unreadable_lines = transcript_file.unreadable_lines + excluded.unreadable_lines \
         RETURNING file_id",
    )
    .bind(file.path.as_str())
    .bind(harness_text(file.account.harness))
    .bind(file.account.name.as_ref())
    .bind(to_bits(file.identity.inode))
    .bind(signed(offset))
    .bind(signed(unreadable))
    .fetch_one(&mut **transaction)
    .await
    .context("storing a transcript's cursor")
}

/// Keeps sessions whose span overlaps the range.
fn push_session_span(query: &mut QueryBuilder<Sqlite>, range: &TranscriptTimeRange) {
    if let Some(since) = range.since() {
        query
            .push(" AND s.last_at_us >= ")
            .push_bind(since.as_microsecond());
    }
    if let Some(until) = range.until() {
        query
            .push(" AND s.started_at_us <= ")
            .push_bind(until.as_microsecond());
    }
}

/// Keeps turns prompted in the range.
fn push_prompt_time(query: &mut QueryBuilder<Sqlite>, range: &TranscriptTimeRange) {
    if let Some(since) = range.since() {
        query
            .push(" AND t.prompt_at_us >= ")
            .push_bind(since.as_microsecond());
    }
    if let Some(until) = range.until() {
        query
            .push(" AND t.prompt_at_us <= ")
            .push_bind(until.as_microsecond());
    }
}

/// Keeps sessions of the filter's harness, account, and project.
fn push_session_scope(query: &mut QueryBuilder<Sqlite>, filter: &TranscriptSessionFilter) {
    if let Some(harness) = filter.harness {
        query
            .push(" AND s.harness = ")
            .push_bind(harness_text(harness));
    }
    if let Some(account) = &filter.account {
        query
            .push(" AND s.account = ")
            .push_bind(account.as_ref().to_owned());
    }
    if let Some(project) = &filter.project_path {
        match project
            .as_path()
            .to_str()
            .map(|path| path.trim_end_matches('/'))
        {
            None => {
                query.push(" AND 0");
            }
            Some("") => {}
            Some(path) => {
                let under = format!("{path}/");
                let worktrees = format!("{path}.worktrees/");
                query
                    .push(" AND (s.cwd = ")
                    .push_bind(path.to_owned())
                    .push(" OR substr(s.cwd, 1, ")
                    .push_bind(char_count(&under))
                    .push(") = ")
                    .push_bind(under)
                    .push(" OR substr(s.cwd, 1, ")
                    .push_bind(char_count(&worktrees))
                    .push(") = ")
                    .push_bind(worktrees)
                    .push(")");
            }
        }
    }
}

fn char_count(text: &str) -> i64 {
    i64::try_from(text.chars().count()).unwrap_or(i64::MAX)
}

/// The query as FTS5 reads it, limited to the scope's column. Terms hold no double quote, so
/// quoting each keeps its characters from acting as FTS5 syntax.
fn fts_match(query: &TranscriptSearchQuery, scope: TranscriptTextScope) -> String {
    let column = match scope {
        TranscriptTextScope::PromptsAndAnswers => return query.to_fts5_match(),
        TranscriptTextScope::Prompts => "prompt",
        TranscriptTextScope::Answers => "answer",
    };
    query
        .terms()
        .iter()
        .map(|term| match term {
            TranscriptSearchTerm::Word(text) => format!("{column} : \"{text}\"*"),
            TranscriptSearchTerm::Phrase(text) => format!("{column} : \"{text}\""),
        })
        .collect::<Vec<_>>()
        .join(" AND ")
}

/// A snippet, when its column matched, with the matches marked as clients show them.
fn snippet_text(snippet: Option<String>) -> Option<TranscriptText> {
    let snippet = snippet.filter(|snippet| snippet.contains(SNIPPET_MATCH_START))?;
    Some(TranscriptText::new(
        &snippet
            .replace(SNIPPET_MATCH_START, SNIPPET_MATCH_START_SHOWN)
            .replace(SNIPPET_MATCH_END, SNIPPET_MATCH_END_SHOWN),
    ))
}

/// Adds each session's subagent totals, down to [`SUBAGENT_DEPTH_MAX`] levels of subagents.
async fn add_subagent_totals(
    sessions: &mut [StoredTranscriptSession],
    transaction: &mut sqlx::Transaction<'_, Sqlite>,
) -> anyhow::Result<()> {
    if sessions.is_empty() {
        return Ok(());
    }
    let mut query = QueryBuilder::<Sqlite>::new(
        "WITH RECURSIVE descendant (root, session_id, file_id, depth) AS (\
         SELECT c.parent_session_id, c.session_id, c.file_id, 1 FROM transcript_session c \
         WHERE c.parent_session_id IN (",
    );
    let mut roots = query.separated(", ");
    for session in sessions.iter() {
        roots.push_bind(session.row.id.as_ref().to_owned());
    }
    query
        .push(
            ") UNION ALL SELECT d.root, c.session_id, c.file_id, d.depth + 1 FROM descendant d \
             JOIN transcript_session c ON c.parent_session_id = d.session_id WHERE d.depth < ",
        )
        .push_bind(SUBAGENT_DEPTH_MAX)
        .push(
            ") SELECT d.root AS root, COUNT(*) AS subagents, \
             SUM(c.tokens_input) AS tokens_input, SUM(c.tokens_cache_read) AS tokens_cache_read, \
             SUM(c.tokens_cache_write) AS tokens_cache_write, \
             SUM(c.tokens_output) AS tokens_output, SUM(c.tool_calls) AS tool_calls, \
             SUM(c.tool_failures) AS tool_failures, SUM(c.api_retries) AS api_retries, \
             SUM(c.api_errors) AS api_errors FROM descendant d \
             JOIN transcript_session c ON c.file_id = d.file_id GROUP BY d.root",
        );
    let rows = query
        .build()
        .fetch_all(&mut **transaction)
        .await
        .context("adding up subagents")?;
    let mut totals = HashMap::new();
    for row in &rows {
        totals.insert(
            row.try_get::<String, _>("root")?,
            TranscriptSubagentTotals {
                subagents: unsigned(row.try_get("subagents")?),
                tokens: decode_tokens(row, "tokens_")?,
                tool_calls: unsigned(row.try_get("tool_calls")?),
                tool_failures: unsigned(row.try_get("tool_failures")?),
                api_retries: unsigned(row.try_get("api_retries")?),
                api_errors: unsigned(row.try_get("api_errors")?),
            },
        );
    }
    for session in sessions {
        if let Some(totals) = totals.get(session.row.id.as_ref()) {
            session.row.subagents = *totals;
        }
    }
    Ok(())
}

fn decode_session(row: &SqliteRow) -> anyhow::Result<StoredTranscriptSession> {
    Ok(StoredTranscriptSession {
        key: TranscriptSessionKey(row.try_get("file_id")?),
        row: TranscriptSessionRow {
            id: TranscriptSessionId::try_new(row.try_get("session_id")?)?,
            account: TranscriptAccount {
                harness: decode_harness(&row.try_get::<String, _>("harness")?)?,
                name: ClaudeAccountName::try_new(row.try_get("account")?)?,
            },
            project: None,
            cwd: row
                .try_get::<Option<String>, _>("cwd")?
                .map(AgentWorkingDirectory::try_new)
                .transpose()?,
            branch: label(row.try_get("git_branch")?),
            title: label(row.try_get("title")?),
            model: label(row.try_get("model")?),
            started_at: optional_timestamp(row.try_get("started_at_us")?)?,
            last_at: optional_timestamp(row.try_get("last_at_us")?)?,
            turns: turn_count(row.try_get("turns")?),
            active: duration(row.try_get("active_us")?),
            waiting: duration(row.try_get("waiting_us")?),
            tokens: decode_tokens(row, "tokens_")?,
            counts: decode_counts(row)?,
            subagents: TranscriptSubagentTotals::default(),
        },
    })
}

fn decode_state(
    row: &SqliteRow,
    open_turn: Option<TranscriptTurn>,
) -> anyhow::Result<TranscriptDigestState> {
    let session_id = |column: &str| -> anyhow::Result<Option<TranscriptSessionId>> {
        Ok(row
            .try_get::<Option<String>, _>(column)?
            .map(TranscriptSessionId::try_new)
            .transpose()?)
    };
    let facts = TranscriptFacts {
        session_id: session_id("facts_session_id")?,
        parent_session_id: session_id("facts_parent_session_id")?,
        cwd: row
            .try_get::<Option<String>, _>("cwd")?
            .map(AgentWorkingDirectory::try_new)
            .transpose()?,
        git_branch: label(row.try_get("git_branch")?),
        harness_version: label(row.try_get("harness_version")?),
        model: label(row.try_get("model")?),
        inherited_history_end: row
            .try_get::<Option<i64>, _>("inherited_history_end")?
            .map(|end| TranscriptOrdinal::new(unsigned(end))),
    };
    let title = match (
        label(row.try_get("title")?),
        row.try_get::<Option<i64>, _>("title_source")?,
    ) {
        (Some(text), Some(source)) => Some(TranscriptTitle {
            text,
            source: decode_title_source(source)?,
        }),
        _ => None,
    };
    let totals = decode_tokens(row, "tokens_")?;
    let tokens = match row.try_get::<String, _>("token_accounting")?.as_str() {
        ACCOUNTING_PER_MESSAGE => TranscriptTokenLedger::PerMessage {
            totals,
            last_message: row
                .try_get::<Option<String>, _>("last_message_id")?
                .map(|id| -> anyhow::Result<_> {
                    Ok((
                        TranscriptMessageId::try_new(id)?,
                        decode_tokens(row, "last_message_")?,
                    ))
                })
                .transpose()?,
        },
        ACCOUNTING_CUMULATIVE => {
            let base = decode_tokens(row, "tokens_base_")?;
            TranscriptTokenLedger::Cumulative {
                base,
                latest: totals.saturating_sub(base),
            }
        }
        other => anyhow::bail!("the transcript index names an unknown token accounting {other:?}"),
    };
    Ok(TranscriptDigestState {
        facts,
        title,
        started_at: optional_timestamp(row.try_get("started_at_us")?)?,
        last_at: optional_timestamp(row.try_get("last_at_us")?)?,
        turns_completed: turn_count(row.try_get("turns_completed")?),
        active_completed: duration(row.try_get("active_completed_us")?),
        waiting: duration(row.try_get("waiting_us")?),
        tokens,
        counts: decode_counts(row)?,
        open_turn,
    })
}

fn decode_turn(row: &SqliteRow) -> anyhow::Result<TranscriptTurn> {
    Ok(TranscriptTurn {
        index: turn_index(row.try_get("turn_index")?),
        prompt_at: timestamp(row.try_get("prompt_at_us")?)?,
        end_at: timestamp(row.try_get("end_at_us")?)?,
        waiting_before: duration(row.try_get("waiting_before_us")?),
        prompt: TranscriptText::new(&row.try_get::<String, _>("prompt")?),
        answer: row
            .try_get::<Option<String>, _>("answer")?
            .map(|answer| TranscriptText::new(&answer)),
        answer_message_id: row
            .try_get::<Option<String>, _>("answer_message_id")?
            .map(TranscriptMessageId::try_new)
            .transpose()?,
        tool_calls: unsigned(row.try_get("tool_calls")?),
        tool_failures: unsigned(row.try_get("tool_failures")?),
        tokens: decode_tokens(row, "tokens_")?,
    })
}

fn decode_tokens(row: &SqliteRow, prefix: &str) -> anyhow::Result<TranscriptTokens> {
    let count = |name: &str| -> anyhow::Result<TranscriptTokenCount> {
        let value: Option<i64> = row.try_get(format!("{prefix}{name}").as_str())?;
        Ok(TranscriptTokenCount::new(unsigned(value.unwrap_or(0))))
    };
    Ok(TranscriptTokens {
        input: count("input")?,
        cache_read: count("cache_read")?,
        cache_write: count("cache_write")?,
        output: count("output")?,
    })
}

fn decode_counts(row: &SqliteRow) -> anyhow::Result<TranscriptCounts> {
    let count = |name: &str| -> anyhow::Result<u64> { Ok(unsigned(row.try_get(name)?)) };
    Ok(TranscriptCounts {
        tool_calls: count("tool_calls")?,
        tool_failures: count("tool_failures")?,
        api_retries: count("api_retries")?,
        api_errors: count("api_errors")?,
        interrupts: count("interrupts")?,
        compactions: count("compactions")?,
    })
}

const fn harness_text(harness: AgentHarness) -> &'static str {
    match harness {
        AgentHarness::ClaudeCode => HARNESS_CLAUDE,
        AgentHarness::Codex => HARNESS_CODEX,
    }
}

fn decode_harness(text: &str) -> anyhow::Result<AgentHarness> {
    match text {
        HARNESS_CLAUDE => Ok(AgentHarness::ClaudeCode),
        HARNESS_CODEX => Ok(AgentHarness::Codex),
        other => anyhow::bail!("the transcript index names an unknown harness {other:?}"),
    }
}

const fn title_source_code(source: TranscriptTitleSource) -> i64 {
    match source {
        TranscriptTitleSource::Generated => 0,
        TranscriptTitleSource::AgentName => 1,
        TranscriptTitleSource::Custom => 2,
    }
}

fn decode_title_source(code: i64) -> anyhow::Result<TranscriptTitleSource> {
    match code {
        0 => Ok(TranscriptTitleSource::Generated),
        1 => Ok(TranscriptTitleSource::AgentName),
        2 => Ok(TranscriptTitleSource::Custom),
        other => anyhow::bail!("the transcript index names an unknown title source {other}"),
    }
}

fn label(text: Option<String>) -> Option<TranscriptLabel> {
    TranscriptLabel::from_text(&text?)
}

fn timestamp(micros: i64) -> anyhow::Result<Timestamp> {
    Timestamp::from_microsecond(micros).context("the transcript index holds an unreadable time")
}

fn optional_timestamp(micros: Option<i64>) -> anyhow::Result<Option<Timestamp>> {
    micros.map(timestamp).transpose()
}

fn duration(micros: i64) -> Duration {
    Duration::from_micros(unsigned(micros))
}

fn micros(duration: Duration) -> i64 {
    i64::try_from(duration.as_micros()).unwrap_or(i64::MAX)
}

fn turn_index(index: i64) -> TranscriptTurnIndex {
    TranscriptTurnIndex::new(turn_count(index))
}

fn turn_count(count: i64) -> u32 {
    u32::try_from(count.max(0)).unwrap_or(u32::MAX)
}

fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn unsigned(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn limit_bind(limit: usize) -> i64 {
    i64::try_from(limit).unwrap_or(i64::MAX)
}

/// Inode numbers span the whole unsigned range, so they are stored by their bits.
const fn to_bits(value: u64) -> i64 {
    i64::from_ne_bytes(value.to_ne_bytes())
}

const fn from_bits(value: i64) -> u64 {
    u64::from_ne_bytes(value.to_ne_bytes())
}
