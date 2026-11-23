use anyhow::Context as _;
use mimux_application::agents::agent_thread_store::{
    AgentStoreIdentity, AgentSyncRevisionRange, AgentThreadReadStore, AgentThreadWriteStore,
    ClosedAgentThread, OwnAgentRow, StoredAgentThread, WrittenAgentReview,
};
use mimux_models::agents::{
    AgentActivityRevision, AgentClosedThreadsCursor, AgentConversationId, AgentHostName,
    AgentOwnerEpoch, AgentReviewEpoch, AgentStoreIncarnation, AgentSyncCursor, AgentSyncRevision,
    AgentThread, AgentThreadEnd, AgentThreadKey, AgentThreadOwnership, AgentThreadReview,
    AgentThreadReviewDecision, AgentThreadSearch, AgentThreadVersion, AgentTime,
};

use super::agent_thread_encoding::{
    ThreadState, decode_counter, decode_harness, encode_counter, encode_harness,
};
use crate::app_db::{SqliteAppDbRead, SqliteAppDbTransaction};

pub struct SqliteAgentThreadStore;

/// A thread's columns, as every read selects them.
struct ThreadRow {
    harness: String,
    conversation_id: String,
    owner_host: String,
    owner_epoch: i64,
    activity_revision: i64,
    ended_at: Option<i64>,
    state: String,
}

impl ThreadRow {
    fn decode(self) -> anyhow::Result<AgentThread> {
        let state = ThreadState::decode(&self.state)?;
        let ended = match (self.ended_at, state.ended_reason()) {
            (Some(at), Some(reason)) => Some(AgentThreadEnd {
                at: AgentTime::from_unix_micros(at),
                reason,
            }),
            (None, None) => None,
            _ => anyhow::bail!("a stored agent thread's end lacks its time or reason"),
        };
        let parts = state.into_parts()?;
        Ok(AgentThread {
            key: decode_key(&self.harness, self.conversation_id)?,
            owner: decode_host(self.owner_host)?,
            version: decode_version(self.owner_epoch, self.activity_revision)?,
            session: parts.session,
            pane: parts.pane,
            working_directory: parts.working_directory,
            claude_home: parts.claude_home,
            title: parts.title,
            tasks: parts.tasks,
            activity: parts.activity,
            typed_answer: parts.typed_answer,
            turn_started_at: parts.turn_started_at,
            activity_changed_at: parts.activity_changed_at,
            reported_at: parts.reported_at,
            context: parts.context,
            context_tokens: parts.context_tokens,
            subagents: parts.subagents,
            first_seen_at: parts.first_seen_at,
            ended,
        })
    }
}

/// A review's columns, each absent for a thread without one.
struct ReviewRow {
    author_host: Option<String>,
    review_epoch: Option<i64>,
    decision: Option<String>,
    owner_epoch: Option<i64>,
    activity_revision: Option<i64>,
    decided_at: Option<i64>,
}

impl ReviewRow {
    fn decode(self) -> anyhow::Result<Option<AgentThreadReview>> {
        let (
            Some(author_host),
            Some(review_epoch),
            Some(decision),
            Some(owner_epoch),
            Some(activity_revision),
            Some(decided_at),
        ) = (
            self.author_host,
            self.review_epoch,
            self.decision,
            self.owner_epoch,
            self.activity_revision,
            self.decided_at,
        )
        else {
            return Ok(None);
        };
        let version = decode_version(owner_epoch, activity_revision)?;
        let decision = match decision.as_str() {
            "closed" => AgentThreadReviewDecision::Closed(version),
            "reopened" => AgentThreadReviewDecision::Reopened(version),
            _ => anyhow::bail!("unknown stored review decision `{decision}`"),
        };
        Ok(Some(AgentThreadReview {
            author: decode_host(author_host)?,
            epoch: AgentReviewEpoch::new(decode_counter(review_epoch)?),
            decision,
            decided_at: AgentTime::from_unix_micros(decided_at),
        }))
    }
}

fn decode_key(harness: &str, conversation: String) -> anyhow::Result<AgentThreadKey> {
    Ok(AgentThreadKey {
        harness: decode_harness(harness)?,
        conversation: AgentConversationId::try_new(conversation)
            .context("decoding a stored conversation ID")?,
    })
}

fn decode_host(raw: String) -> anyhow::Result<AgentHostName> {
    AgentHostName::try_new(raw).context("decoding a stored agent host")
}

fn decode_version(owner_epoch: i64, activity_revision: i64) -> anyhow::Result<AgentThreadVersion> {
    Ok(AgentThreadVersion {
        owner_epoch: AgentOwnerEpoch::new(decode_counter(owner_epoch)?),
        activity_revision: AgentActivityRevision::new(decode_counter(activity_revision)?),
    })
}

fn decode_sync_rev(raw: Option<i64>) -> anyhow::Result<AgentSyncRevision> {
    Ok(AgentSyncRevision::new(decode_counter(raw.unwrap_or(0))?))
}

/// Keeps every bit of the random incarnation in SQLite's signed integer.
const fn encode_incarnation(incarnation: AgentStoreIncarnation) -> i64 {
    i64::from_be_bytes(incarnation.get().to_be_bytes())
}

const fn decode_incarnation(raw: i64) -> AgentStoreIncarnation {
    AgentStoreIncarnation::new(u64::from_be_bytes(raw.to_be_bytes()))
}

fn encode_limit(limit: usize) -> i64 {
    i64::try_from(limit).unwrap_or(i64::MAX)
}

/// The search's words as a JSON array of `LIKE` patterns escaped with `\`, each matching text
/// that contains the word; an empty array matches every thread.
fn encode_search(search: Option<&AgentThreadSearch>) -> String {
    let patterns: Vec<String> = search
        .map_or_default(AgentThreadSearch::words)
        .iter()
        .map(|word| {
            let mut pattern = String::with_capacity(word.len() + 2);
            pattern.push('%');
            for character in word.chars() {
                if matches!(character, '\\' | '%' | '_') {
                    pattern.push('\\');
                }
                pattern.push(character);
            }
            pattern.push('%');
            pattern
        })
        .collect();
    serde_json::Value::from(patterns).to_string()
}

/// A thread's columns joined with its review's, as the listing reads select them.
struct ListedRow {
    harness: String,
    conversation_id: String,
    owner_host: String,
    owner_epoch: i64,
    activity_revision: i64,
    ended_at: Option<i64>,
    state: String,
    settles_at: Option<i64>,
    author_host: Option<String>,
    review_epoch: Option<i64>,
    decision: Option<String>,
    review_owner_epoch: Option<i64>,
    review_activity_revision: Option<i64>,
    decided_at: Option<i64>,
}

impl ListedRow {
    fn decode(self) -> anyhow::Result<(StoredAgentThread, Option<AgentTime>)> {
        let review = ReviewRow {
            author_host: self.author_host,
            review_epoch: self.review_epoch,
            decision: self.decision,
            owner_epoch: self.review_owner_epoch,
            activity_revision: self.review_activity_revision,
            decided_at: self.decided_at,
        }
        .decode()?;
        let thread = ThreadRow {
            harness: self.harness,
            conversation_id: self.conversation_id,
            owner_host: self.owner_host,
            owner_epoch: self.owner_epoch,
            activity_revision: self.activity_revision,
            ended_at: self.ended_at,
            state: self.state,
        }
        .decode()?;
        Ok((
            StoredAgentThread { thread, review },
            self.settles_at.map(AgentTime::from_unix_micros),
        ))
    }

    fn decode_closed(self) -> anyhow::Result<ClosedAgentThread> {
        let (stored, settles_at) = self.decode()?;
        let closed_at = settles_at.context("a closed agent thread lacks its closing instant")?;
        Ok(ClosedAgentThread { stored, closed_at })
    }
}

/// A thread's columns and its owner's sync revision of it.
struct OwnThreadRow {
    harness: String,
    conversation_id: String,
    owner_host: String,
    owner_epoch: i64,
    activity_revision: i64,
    ended_at: Option<i64>,
    state: String,
    sync_rev: i64,
}

impl AgentThreadReadStore<SqliteAppDbRead> for SqliteAgentThreadStore {
    async fn own_live_threads(
        &self,
        owner: &AgentHostName,
        limit: usize,
        read: &mut SqliteAppDbRead,
    ) -> anyhow::Result<Vec<AgentThread>> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let owner = owner.as_ref();
        sqlx::query_as!(
            ThreadRow,
            "SELECT harness, conversation_id, owner_host, owner_epoch, activity_revision, \
                    ended_at, state \
             FROM agent_thread \
             WHERE owner_host = ?1 AND ended_at IS NULL \
             ORDER BY last_activity_at DESC \
             LIMIT ?2",
            owner,
            limit,
        )
        .fetch_all(read.connection())
        .await
        .context("reading this host's live agent threads")?
        .into_iter()
        .map(ThreadRow::decode)
        .collect()
    }

    async fn thread(
        &self,
        key: &AgentThreadKey,
        read: &mut SqliteAppDbRead,
    ) -> anyhow::Result<Option<StoredAgentThread>> {
        let harness = encode_harness(key.harness);
        let conversation = key.conversation.as_ref();
        let row = sqlx::query!(
            r#"SELECT thread.harness, thread.conversation_id, thread.owner_host,
                      thread.owner_epoch, thread.activity_revision, thread.ended_at, thread.state,
                      review.author_host AS "author_host?",
                      review.review_epoch AS "review_epoch?",
                      review.decision AS "decision?",
                      review.owner_epoch AS "review_owner_epoch?",
                      review.activity_revision AS "review_activity_revision?",
                      review.decided_at AS "decided_at?"
               FROM agent_thread AS thread
               LEFT JOIN agent_thread_review AS review
                 ON review.harness = thread.harness
                AND review.conversation_id = thread.conversation_id
               WHERE thread.harness = ?1 AND thread.conversation_id = ?2"#,
            harness,
            conversation,
        )
        .fetch_optional(read.connection())
        .await
        .context("reading a stored agent thread")?;
        let Some(row) = row else {
            return Ok(None);
        };
        let review = ReviewRow {
            author_host: row.author_host,
            review_epoch: row.review_epoch,
            decision: row.decision,
            owner_epoch: row.review_owner_epoch,
            activity_revision: row.review_activity_revision,
            decided_at: row.decided_at,
        }
        .decode()?;
        let thread = ThreadRow {
            harness: row.harness,
            conversation_id: row.conversation_id,
            owner_host: row.owner_host,
            owner_epoch: row.owner_epoch,
            activity_revision: row.activity_revision,
            ended_at: row.ended_at,
            state: row.state,
        }
        .decode()?;
        Ok(Some(StoredAgentThread { thread, review }))
    }

    async fn own_threads(
        &self,
        owner: &AgentHostName,
        range: AgentSyncRevisionRange,
        limit: usize,
        read: &mut SqliteAppDbRead,
    ) -> anyhow::Result<Vec<OwnAgentRow<AgentThread>>> {
        let owner = owner.as_ref();
        let after = encode_counter(range.after.get())?;
        let through = encode_counter(range.through.get())?;
        let limit = encode_limit(limit);
        sqlx::query_as!(
            OwnThreadRow,
            "SELECT harness, conversation_id, owner_host, owner_epoch, activity_revision, \
                    ended_at, state, sync_rev \
             FROM agent_thread \
             WHERE owner_host = ?1 AND sync_rev > ?2 AND sync_rev <= ?3 \
             ORDER BY sync_rev \
             LIMIT ?4",
            owner,
            after,
            through,
            limit,
        )
        .fetch_all(read.connection())
        .await
        .context("reading a host's agent threads after a sync revision")?
        .into_iter()
        .map(|row| {
            Ok(OwnAgentRow {
                sync_rev: decode_sync_rev(Some(row.sync_rev))?,
                row: ThreadRow {
                    harness: row.harness,
                    conversation_id: row.conversation_id,
                    owner_host: row.owner_host,
                    owner_epoch: row.owner_epoch,
                    activity_revision: row.activity_revision,
                    ended_at: row.ended_at,
                    state: row.state,
                }
                .decode()?,
            })
        })
        .collect()
    }

    async fn own_reviews(
        &self,
        author: &AgentHostName,
        range: AgentSyncRevisionRange,
        limit: usize,
        read: &mut SqliteAppDbRead,
    ) -> anyhow::Result<Vec<OwnAgentRow<WrittenAgentReview>>> {
        let author = author.as_ref();
        let after = encode_counter(range.after.get())?;
        let through = encode_counter(range.through.get())?;
        let limit = encode_limit(limit);
        let rows = sqlx::query!(
            "SELECT harness, conversation_id, author_host, review_epoch, decision, owner_epoch, \
                    activity_revision, decided_at, sync_rev \
             FROM agent_thread_review \
             WHERE author_host = ?1 AND sync_rev > ?2 AND sync_rev <= ?3 \
             ORDER BY sync_rev \
             LIMIT ?4",
            author,
            after,
            through,
            limit,
        )
        .fetch_all(read.connection())
        .await
        .context("reading a host's reviews after a sync revision")?;
        rows.into_iter()
            .map(|row| {
                let review = ReviewRow {
                    author_host: Some(row.author_host),
                    review_epoch: Some(row.review_epoch),
                    decision: Some(row.decision),
                    owner_epoch: Some(row.owner_epoch),
                    activity_revision: Some(row.activity_revision),
                    decided_at: Some(row.decided_at),
                }
                .decode()?
                .context("a stored review lacks its decision")?;
                Ok(OwnAgentRow {
                    sync_rev: decode_sync_rev(Some(row.sync_rev))?,
                    row: WrittenAgentReview {
                        key: decode_key(&row.harness, row.conversation_id)?,
                        review,
                    },
                })
            })
            .collect()
    }

    async fn sync_peer(
        &self,
        peer: &AgentHostName,
        read: &mut SqliteAppDbRead,
    ) -> anyhow::Result<Option<AgentSyncCursor>> {
        let peer = peer.as_ref();
        let row = sqlx::query!(
            "SELECT incarnation, sync_rev FROM agent_sync_peer WHERE peer_host = ?1",
            peer,
        )
        .fetch_optional(read.connection())
        .await
        .context("reading a peer's sync cursor")?;
        row.map(|row| {
            Ok(AgentSyncCursor {
                incarnation: decode_incarnation(row.incarnation),
                sync_rev: decode_sync_rev(Some(row.sync_rev))?,
            })
        })
        .transpose()
    }

    async fn unclosed_threads(
        &self,
        now: AgentTime,
        limit: usize,
        read: &mut SqliteAppDbRead,
    ) -> anyhow::Result<Vec<StoredAgentThread>> {
        let now = now.unix_micros();
        let limit = encode_limit(limit);
        sqlx::query_as!(
            ListedRow,
            r#"SELECT thread.harness, thread.conversation_id, thread.owner_host,
                      thread.owner_epoch, thread.activity_revision, thread.ended_at, thread.state,
                      thread.settles_at,
                      review.author_host AS "author_host?",
                      review.review_epoch AS "review_epoch?",
                      review.decision AS "decision?",
                      review.owner_epoch AS "review_owner_epoch?",
                      review.activity_revision AS "review_activity_revision?",
                      review.decided_at AS "decided_at?"
               FROM agent_thread AS thread
               LEFT JOIN agent_thread_review AS review
                 ON review.harness = thread.harness
                AND review.conversation_id = thread.conversation_id
               WHERE thread.settles_at IS NULL OR thread.settles_at > ?1
               ORDER BY thread.last_activity_at DESC, thread.harness, thread.conversation_id
               LIMIT ?2"#,
            now,
            limit,
        )
        .fetch_all(read.connection())
        .await
        .context("reading the agent threads not closed")?
        .into_iter()
        .map(|row| row.decode().map(|(stored, _)| stored))
        .collect()
    }

    async fn closed_threads(
        &self,
        now: AgentTime,
        search: Option<&AgentThreadSearch>,
        after: Option<&AgentClosedThreadsCursor>,
        limit: usize,
        read: &mut SqliteAppDbRead,
    ) -> anyhow::Result<Vec<ClosedAgentThread>> {
        let now = now.unix_micros();
        let search = encode_search(search);
        let limit = encode_limit(limit);
        let rows = match after {
            None => newest_closed_rows(now, &search, limit, read).await,
            Some(after) => closed_rows_after(now, after, &search, limit, read).await,
        }
        .context("reading closed agent threads")?;
        rows.into_iter().map(ListedRow::decode_closed).collect()
    }

    async fn holds_closed_after(
        &self,
        owner: &AgentHostName,
        after: &AgentClosedThreadsCursor,
        read: &mut SqliteAppDbRead,
    ) -> anyhow::Result<bool> {
        let owner = owner.as_ref();
        let closed_at = after.closed_at.unix_micros();
        let harness = encode_harness(after.key.harness);
        let conversation = after.key.conversation.as_ref();
        sqlx::query_scalar!(
            r#"SELECT EXISTS (
                   SELECT 1 FROM agent_thread
                   WHERE owner_host = ?1 AND settles_at <= ?2
                     AND (settles_at < ?2 OR (harness, conversation_id) > (?3, ?4))
               ) AS "closed_after!: bool""#,
            owner,
            closed_at,
            harness,
            conversation,
        )
        .fetch_one(read.connection())
        .await
        .context("reading whether a host holds older closed agent threads")
    }

    async fn next_settles_at(
        &self,
        now: AgentTime,
        read: &mut SqliteAppDbRead,
    ) -> anyhow::Result<Option<AgentTime>> {
        let now = now.unix_micros();
        let next = sqlx::query_scalar!(
            r#"SELECT MIN(settles_at) AS "settles_at?: i64" FROM agent_thread
               WHERE settles_at > ?1"#,
            now,
        )
        .fetch_one(read.connection())
        .await
        .context("reading when an agent thread settles next")?;
        Ok(next.map(AgentTime::from_unix_micros))
    }
}

impl AgentThreadWriteStore<SqliteAppDbTransaction> for SqliteAgentThreadStore {
    async fn identity(
        &self,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<Option<AgentStoreIdentity>> {
        let row = sqlx::query!(
            "SELECT host_name, incarnation, sync_rev FROM agent_store WHERE agent_store_id = 1"
        )
        .fetch_optional(tx.connection())
        .await
        .context("reading the agent store's identity")?;
        row.map(|row| {
            Ok(AgentStoreIdentity {
                host: decode_host(row.host_name)?,
                incarnation: decode_incarnation(row.incarnation),
                sync_rev: decode_sync_rev(Some(row.sync_rev))?,
            })
        })
        .transpose()
    }

    async fn put_identity(
        &self,
        identity: &AgentStoreIdentity,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<()> {
        let host = identity.host.as_ref();
        let incarnation = encode_incarnation(identity.incarnation);
        let sync_rev = encode_counter(identity.sync_rev.get())?;
        sqlx::query!(
            "INSERT INTO agent_store (agent_store_id, host_name, incarnation, sync_rev) \
             VALUES (1, ?1, ?2, ?3) \
             ON CONFLICT (agent_store_id) DO UPDATE SET \
                 host_name = excluded.host_name, \
                 incarnation = excluded.incarnation, \
                 sync_rev = excluded.sync_rev",
            host,
            incarnation,
            sync_rev,
        )
        .execute(tx.connection())
        .await
        .context("writing the agent store's identity")?;
        Ok(())
    }

    async fn sync_rev_max(
        &self,
        owner: &AgentHostName,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<AgentSyncRevision> {
        let owner = owner.as_ref();
        let highest = sqlx::query_scalar!(
            r#"SELECT MAX(sync_rev) AS "sync_rev?: i64" FROM (
                   SELECT MAX(sync_rev) AS sync_rev FROM agent_thread WHERE owner_host = ?1
                   UNION ALL
                   SELECT MAX(sync_rev) AS sync_rev FROM agent_thread_review
                   WHERE author_host = ?1
               )"#,
            owner,
        )
        .fetch_one(tx.connection())
        .await
        .context("reading a host's highest sync revision")?;
        decode_sync_rev(highest)
    }

    async fn held_threads_of_owner(
        &self,
        owner: &AgentHostName,
        limit: usize,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<Vec<StoredAgentThread>> {
        let owner = owner.as_ref();
        let limit = encode_limit(limit);
        sqlx::query_as!(
            ListedRow,
            r#"SELECT thread.harness, thread.conversation_id, thread.owner_host,
                      thread.owner_epoch, thread.activity_revision, thread.ended_at, thread.state,
                      thread.settles_at,
                      review.author_host AS "author_host?",
                      review.review_epoch AS "review_epoch?",
                      review.decision AS "decision?",
                      review.owner_epoch AS "review_owner_epoch?",
                      review.activity_revision AS "review_activity_revision?",
                      review.decided_at AS "decided_at?"
               FROM agent_thread AS thread
               LEFT JOIN agent_thread_review AS review
                 ON review.harness = thread.harness
                AND review.conversation_id = thread.conversation_id
               WHERE thread.owner_host = ?1
               ORDER BY thread.sync_rev, thread.harness, thread.conversation_id
               LIMIT ?2"#,
            owner,
            limit,
        )
        .fetch_all(tx.connection())
        .await
        .context("reading a host's held agent threads")?
        .into_iter()
        .map(|row| row.decode().map(|(stored, _)| stored))
        .collect()
    }

    async fn held_reviews_of_author(
        &self,
        author: &AgentHostName,
        limit: usize,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<Vec<WrittenAgentReview>> {
        let author = author.as_ref();
        let limit = encode_limit(limit);
        let rows = sqlx::query!(
            "SELECT harness, conversation_id, author_host, review_epoch, decision, owner_epoch, \
                    activity_revision, decided_at \
             FROM agent_thread_review WHERE author_host = ?1 \
             ORDER BY sync_rev, harness, conversation_id \
             LIMIT ?2",
            author,
            limit,
        )
        .fetch_all(tx.connection())
        .await
        .context("reading a host's held reviews")?;
        rows.into_iter()
            .map(|row| {
                let review = ReviewRow {
                    author_host: Some(row.author_host),
                    review_epoch: Some(row.review_epoch),
                    decision: Some(row.decision),
                    owner_epoch: Some(row.owner_epoch),
                    activity_revision: Some(row.activity_revision),
                    decided_at: Some(row.decided_at),
                }
                .decode()?
                .context("a stored review lacks its decision")?;
                Ok(WrittenAgentReview {
                    key: decode_key(&row.harness, row.conversation_id)?,
                    review,
                })
            })
            .collect()
    }

    async fn review(
        &self,
        key: &AgentThreadKey,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<Option<AgentThreadReview>> {
        let harness = encode_harness(key.harness);
        let conversation = key.conversation.as_ref();
        let row = sqlx::query!(
            "SELECT author_host, review_epoch, decision, owner_epoch, activity_revision, \
                    decided_at \
             FROM agent_thread_review WHERE harness = ?1 AND conversation_id = ?2",
            harness,
            conversation,
        )
        .fetch_optional(tx.connection())
        .await
        .context("reading an agent thread's review")?;
        let Some(row) = row else {
            return Ok(None);
        };
        ReviewRow {
            author_host: Some(row.author_host),
            review_epoch: Some(row.review_epoch),
            decision: Some(row.decision),
            owner_epoch: Some(row.owner_epoch),
            activity_revision: Some(row.activity_revision),
            decided_at: Some(row.decided_at),
        }
        .decode()
    }

    async fn held_thread(
        &self,
        key: &AgentThreadKey,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<Option<AgentThread>> {
        let harness = encode_harness(key.harness);
        let conversation = key.conversation.as_ref();
        sqlx::query_as!(
            ThreadRow,
            "SELECT harness, conversation_id, owner_host, owner_epoch, activity_revision, \
                    ended_at, state \
             FROM agent_thread WHERE harness = ?1 AND conversation_id = ?2",
            harness,
            conversation,
        )
        .fetch_optional(tx.connection())
        .await
        .context("reading a held agent thread")?
        .map(ThreadRow::decode)
        .transpose()
    }

    async fn thread_ownership(
        &self,
        key: &AgentThreadKey,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<Option<AgentThreadOwnership>> {
        let harness = encode_harness(key.harness);
        let conversation = key.conversation.as_ref();
        let row = sqlx::query!(
            "SELECT owner_host, owner_epoch FROM agent_thread \
             WHERE harness = ?1 AND conversation_id = ?2",
            harness,
            conversation,
        )
        .fetch_optional(tx.connection())
        .await
        .context("reading who holds an agent thread")?;
        row.map(|row| {
            Ok(AgentThreadOwnership {
                owner: decode_host(row.owner_host)?,
                epoch: AgentOwnerEpoch::new(decode_counter(row.owner_epoch)?),
            })
        })
        .transpose()
    }

    async fn put_settles_at(
        &self,
        key: &AgentThreadKey,
        settles_at: Option<AgentTime>,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<()> {
        let harness = encode_harness(key.harness);
        let conversation = key.conversation.as_ref();
        let settles_at = settles_at.map(AgentTime::unix_micros);
        sqlx::query!(
            "UPDATE agent_thread SET settles_at = ?3 WHERE harness = ?1 AND conversation_id = ?2",
            harness,
            conversation,
            settles_at,
        )
        .execute(tx.connection())
        .await
        .context("storing when an agent thread settles")?;
        Ok(())
    }

    async fn put_sync_peer(
        &self,
        peer: &AgentHostName,
        cursor: AgentSyncCursor,
        synced_at: AgentTime,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<()> {
        let peer = peer.as_ref();
        let incarnation = encode_incarnation(cursor.incarnation);
        let sync_rev = encode_counter(cursor.sync_rev.get())?;
        let synced_at = synced_at.unix_micros();
        sqlx::query!(
            "INSERT INTO agent_sync_peer (peer_host, incarnation, sync_rev, synced_at) \
             VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT (peer_host) DO UPDATE SET \
                 incarnation = excluded.incarnation, \
                 sync_rev = excluded.sync_rev, \
                 synced_at = excluded.synced_at",
            peer,
            incarnation,
            sync_rev,
            synced_at,
        )
        .execute(tx.connection())
        .await
        .context("storing a peer's sync cursor")?;
        Ok(())
    }

    async fn put_thread(
        &self,
        thread: &AgentThread,
        settles_at: Option<AgentTime>,
        sync_rev: AgentSyncRevision,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<()> {
        let harness = encode_harness(thread.key.harness);
        let conversation = thread.key.conversation.as_ref();
        let owner = thread.owner.as_ref();
        let owner_epoch = encode_counter(thread.version.owner_epoch.get())?;
        let activity_revision = encode_counter(thread.version.activity_revision.get())?;
        let sync_rev = encode_counter(sync_rev.get())?;
        let ended_at = thread.ended.map(|end| end.at.unix_micros());
        let settles_at = settles_at.map(AgentTime::unix_micros);
        let last_activity_at = thread.last_activity_at().unix_micros();
        let state = ThreadState::encode(thread)?;
        sqlx::query!(
            "INSERT INTO agent_thread \
                 (harness, conversation_id, owner_host, owner_epoch, activity_revision, \
                  sync_rev, ended_at, settles_at, last_activity_at, state) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
             ON CONFLICT (harness, conversation_id) DO UPDATE SET \
                 owner_host = excluded.owner_host, \
                 owner_epoch = excluded.owner_epoch, \
                 activity_revision = excluded.activity_revision, \
                 sync_rev = excluded.sync_rev, \
                 ended_at = excluded.ended_at, \
                 settles_at = excluded.settles_at, \
                 last_activity_at = excluded.last_activity_at, \
                 state = excluded.state",
            harness,
            conversation,
            owner,
            owner_epoch,
            activity_revision,
            sync_rev,
            ended_at,
            settles_at,
            last_activity_at,
            state,
        )
        .execute(tx.connection())
        .await
        .context("storing an agent thread")?;
        Ok(())
    }

    async fn put_review(
        &self,
        key: &AgentThreadKey,
        review: &AgentThreadReview,
        sync_rev: AgentSyncRevision,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<()> {
        let harness = encode_harness(key.harness);
        let conversation = key.conversation.as_ref();
        let author = review.author.as_ref();
        let review_epoch = encode_counter(review.epoch.get())?;
        let (decision, version) = match review.decision {
            AgentThreadReviewDecision::Closed(version) => ("closed", version),
            AgentThreadReviewDecision::Reopened(version) => ("reopened", version),
        };
        let owner_epoch = encode_counter(version.owner_epoch.get())?;
        let activity_revision = encode_counter(version.activity_revision.get())?;
        let decided_at = review.decided_at.unix_micros();
        let sync_rev = encode_counter(sync_rev.get())?;
        sqlx::query!(
            "INSERT INTO agent_thread_review \
                 (harness, conversation_id, author_host, review_epoch, decision, owner_epoch, \
                  activity_revision, decided_at, sync_rev) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) \
             ON CONFLICT (harness, conversation_id) DO UPDATE SET \
                 author_host = excluded.author_host, \
                 review_epoch = excluded.review_epoch, \
                 decision = excluded.decision, \
                 owner_epoch = excluded.owner_epoch, \
                 activity_revision = excluded.activity_revision, \
                 decided_at = excluded.decided_at, \
                 sync_rev = excluded.sync_rev",
            harness,
            conversation,
            author,
            review_epoch,
            decision,
            owner_epoch,
            activity_revision,
            decided_at,
            sync_rev,
        )
        .execute(tx.connection())
        .await
        .context("storing an agent thread's review")?;
        Ok(())
    }
}

/// The newest closed threads `search`, a JSON array of `LIKE` patterns, finds, at most `limit`.
async fn newest_closed_rows(
    now: i64,
    search: &str,
    limit: i64,
    read: &mut SqliteAppDbRead,
) -> Result<Vec<ListedRow>, sqlx::Error> {
    sqlx::query_as!(
        ListedRow,
        r#"SELECT thread.harness, thread.conversation_id, thread.owner_host,
              thread.owner_epoch, thread.activity_revision, thread.ended_at,
              thread.state, thread.settles_at,
              review.author_host AS "author_host?",
              review.review_epoch AS "review_epoch?",
              review.decision AS "decision?",
              review.owner_epoch AS "review_owner_epoch?",
              review.activity_revision AS "review_activity_revision?",
              review.decided_at AS "decided_at?"
       FROM agent_thread AS thread
       LEFT JOIN agent_thread_review AS review
         ON review.harness = thread.harness
        AND review.conversation_id = thread.conversation_id
       WHERE thread.settles_at <= ?1
       AND NOT EXISTS (
           SELECT 1 FROM json_each(?2) AS word
           WHERE NOT (
               thread.owner_host LIKE word.value ESCAPE '\'
               OR coalesce(json_extract(thread.state, '$.session'), '')
                  LIKE word.value ESCAPE '\'
               OR coalesce(json_extract(thread.state, '$.title'), '')
                  LIKE word.value ESCAPE '\'
               OR EXISTS (
                   SELECT 1 FROM json_each(thread.state, '$.tasks') AS task
                   WHERE task.value LIKE word.value ESCAPE '\'
               )
               OR EXISTS (
                   SELECT 1 FROM project
                   WHERE project.display_name LIKE word.value ESCAPE '\'
                     AND (json_extract(thread.state, '$.session')
                              = project.mux_session_name
                          OR (substr(json_extract(thread.state, '$.session'),
                                     1, length(project.mux_session_name) + 1)
                                  = project.mux_session_name || '-'
                              AND substr(json_extract(thread.state, '$.session'),
                                         length(project.mux_session_name) + 2)
                                  GLOB '[1-9]*'
                              AND substr(json_extract(thread.state, '$.session'),
                                         length(project.mux_session_name) + 2)
                                  NOT GLOB '*[^0-9]*'))
               )
           )
       )
       ORDER BY thread.settles_at DESC, thread.harness, thread.conversation_id
       LIMIT ?3"#,
        now,
        search,
        limit,
    )
    .fetch_all(read.connection())
    .await
}

/// The closed threads `search` finds after `after` in the closed threads' order, at most
/// `limit`.
async fn closed_rows_after(
    now: i64,
    after: &AgentClosedThreadsCursor,
    search: &str,
    limit: i64,
    read: &mut SqliteAppDbRead,
) -> Result<Vec<ListedRow>, sqlx::Error> {
    let closed_at = after.closed_at.unix_micros();
    let harness = encode_harness(after.key.harness);
    let conversation = after.key.conversation.as_ref();
    sqlx::query_as!(
        ListedRow,
        r#"SELECT thread.harness, thread.conversation_id, thread.owner_host,
              thread.owner_epoch, thread.activity_revision, thread.ended_at,
              thread.state, thread.settles_at,
              review.author_host AS "author_host?",
              review.review_epoch AS "review_epoch?",
              review.decision AS "decision?",
              review.owner_epoch AS "review_owner_epoch?",
              review.activity_revision AS "review_activity_revision?",
              review.decided_at AS "decided_at?"
       FROM agent_thread AS thread
       LEFT JOIN agent_thread_review AS review
         ON review.harness = thread.harness
        AND review.conversation_id = thread.conversation_id
       WHERE thread.settles_at <= ?1 AND thread.settles_at <= ?2
         AND (thread.settles_at < ?2
              OR (thread.harness, thread.conversation_id) > (?3, ?4))
       AND NOT EXISTS (
           SELECT 1 FROM json_each(?5) AS word
           WHERE NOT (
               thread.owner_host LIKE word.value ESCAPE '\'
               OR coalesce(json_extract(thread.state, '$.session'), '')
                  LIKE word.value ESCAPE '\'
               OR coalesce(json_extract(thread.state, '$.title'), '')
                  LIKE word.value ESCAPE '\'
               OR EXISTS (
                   SELECT 1 FROM json_each(thread.state, '$.tasks') AS task
                   WHERE task.value LIKE word.value ESCAPE '\'
               )
               OR EXISTS (
                   SELECT 1 FROM project
                   WHERE project.display_name LIKE word.value ESCAPE '\'
                     AND (json_extract(thread.state, '$.session')
                              = project.mux_session_name
                          OR (substr(json_extract(thread.state, '$.session'),
                                     1, length(project.mux_session_name) + 1)
                                  = project.mux_session_name || '-'
                              AND substr(json_extract(thread.state, '$.session'),
                                         length(project.mux_session_name) + 2)
                                  GLOB '[1-9]*'
                              AND substr(json_extract(thread.state, '$.session'),
                                         length(project.mux_session_name) + 2)
                                  NOT GLOB '*[^0-9]*'))
               )
           )
       )
       ORDER BY thread.settles_at DESC, thread.harness, thread.conversation_id
       LIMIT ?6"#,
        now,
        closed_at,
        harness,
        conversation,
        search,
        limit,
    )
    .fetch_all(read.connection())
    .await
}
