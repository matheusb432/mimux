use anyhow::Context as _;
use mimux_models::agents::{
    AgentHostName, AgentSyncRevision, AgentSyncRow, AgentSyncRowContent, AgentSyncRows, AgentThread,
};

use crate::{
    agents::agent_thread_store::{
        AgentSyncRevisionRange, AgentThreadReadStore, OwnAgentRow, WrittenAgentReview,
    },
    ports::app_db::{AppDb, AppDbReadTransaction as _},
};

/// Bounds the rows of each kind, threads and reviews, that one page reads.
const AGENT_SYNC_ROWS_READ_MAX: usize = 256;

#[derive(Debug)]
pub struct ListAgentSyncRows {
    /// This machine, whose own rows a replicating observer pulls.
    pub host: AgentHostName,
    /// The revisions the observer lacks: after its cursor, through the last one committed, which
    /// both reads see whole.
    pub range: AgentSyncRevisionRange,
}

/// Reads a page of the host's own threads and the reviews it wrote within the range, in
/// revision order, and the revision through which the page holds every such row.
#[cqrsy::query]
pub async fn execute(query: ListAgentSyncRows, db: &impl AppDb) -> anyhow::Result<AgentSyncRows> {
    let store = db.agent_threads();
    let mut read = db.begin_read().await?;
    let threads = store
        .own_threads(
            &query.host,
            query.range,
            AGENT_SYNC_ROWS_READ_MAX,
            &mut read,
        )
        .await?;
    let reviews = store
        .own_reviews(
            &query.host,
            query.range,
            AGENT_SYNC_ROWS_READ_MAX,
            &mut read,
        )
        .await?;
    read.end().await?;
    page(
        threads,
        reviews,
        query.range.through,
        AGENT_SYNC_ROWS_READ_MAX,
    )
}

/// Interleaves the reads by revision. A read that filled its bound may have left rows past its
/// last, so the page stops at the lower last revision of such reads, through which both reads
/// hold every row; otherwise it holds every row through the range.
fn page(
    threads: Vec<OwnAgentRow<AgentThread>>,
    reviews: Vec<OwnAgentRow<WrittenAgentReview>>,
    through: AgentSyncRevision,
    limit: usize,
) -> anyhow::Result<AgentSyncRows> {
    let filled_through =
        |len: usize, last: Option<AgentSyncRevision>| last.filter(|_| len >= limit);
    let bound = [
        filled_through(threads.len(), threads.last().map(|row| row.sync_rev)),
        filled_through(reviews.len(), reviews.last().map(|row| row.sync_rev)),
    ]
    .into_iter()
    .flatten()
    .min()
    .unwrap_or(through);
    let mut rows: Vec<_> = threads
        .into_iter()
        .map(|row| AgentSyncRow {
            sync_rev: row.sync_rev,
            content: AgentSyncRowContent::Thread(Box::new(row.row)),
        })
        .chain(reviews.into_iter().map(|row| AgentSyncRow {
            sync_rev: row.sync_rev,
            content: AgentSyncRowContent::Review {
                key: row.row.key,
                review: row.row.review,
            },
        }))
        .filter(|row| row.sync_rev <= bound)
        .collect();
    rows.sort_by_key(|row| row.sync_rev);
    AgentSyncRows::try_new(rows, bound).context("a host's stored rows share a sync revision")
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        agents::{
            AgentActivity, AgentConversationId, AgentHarness, AgentSubagents, AgentTaskIds,
            AgentThreadKey, AgentThreadReview, AgentThreadReviewDecision, AgentThreadVersion,
            AgentTime,
        },
        terminal_activity::TerminalPaneId,
    };

    use super::*;

    fn key(conversation: &str) -> AgentThreadKey {
        AgentThreadKey {
            harness: AgentHarness::ClaudeCode,
            conversation: AgentConversationId::try_new(conversation.to_owned()).unwrap(),
        }
    }

    fn host() -> AgentHostName {
        AgentHostName::try_new("tower".to_owned()).unwrap()
    }

    fn thread(sync_rev: u64) -> OwnAgentRow<AgentThread> {
        OwnAgentRow {
            sync_rev: AgentSyncRevision::new(sync_rev),
            row: AgentThread {
                key: key(&format!("thread-{sync_rev}")),
                owner: host(),
                version: AgentThreadVersion::default(),
                session: None,
                pane: TerminalPaneId::new(1),
                working_directory: None,
                claude_home: None,
                title: None,
                tasks: AgentTaskIds::default(),
                activity: AgentActivity::Working,
                typed_answer: None,
                turn_started_at: None,
                activity_changed_at: AgentTime::from_unix_micros(1),
                reported_at: AgentTime::from_unix_micros(1),
                context: None,
                context_tokens: None,
                subagents: AgentSubagents::default(),
                first_seen_at: AgentTime::from_unix_micros(1),
                ended: None,
            },
        }
    }

    fn review(sync_rev: u64) -> OwnAgentRow<WrittenAgentReview> {
        OwnAgentRow {
            sync_rev: AgentSyncRevision::new(sync_rev),
            row: WrittenAgentReview {
                key: key("reviewed"),
                review: AgentThreadReview::write(
                    None,
                    host(),
                    AgentThreadReviewDecision::Closed(AgentThreadVersion::default()),
                    AgentTime::from_unix_micros(1),
                ),
            },
        }
    }

    fn revisions(rows: &AgentSyncRows) -> (Vec<u64>, u64) {
        (
            rows.rows().iter().map(|row| row.sync_rev.get()).collect(),
            rows.through().get(),
        )
    }

    #[test]
    fn a_page_interleaves_both_reads_and_holds_the_range_when_neither_filled_its_bound() {
        let rows = page(
            vec![thread(2), thread(5)],
            vec![review(3)],
            AgentSyncRevision::new(9),
            4,
        )
        .unwrap();
        assert_eq!(revisions(&rows), (vec![2, 3, 5], 9));
    }

    #[test]
    fn a_page_stops_where_a_full_read_may_continue() {
        let rows = page(
            vec![thread(2), thread(4), thread(6)],
            vec![review(3), review(5), review(7)],
            AgentSyncRevision::new(20),
            3,
        )
        .unwrap();
        assert_eq!(revisions(&rows), (vec![2, 3, 4, 5, 6], 6));
        let rows = page(
            vec![thread(2)],
            vec![review(3), review(5)],
            AgentSyncRevision::new(20),
            2,
        )
        .unwrap();
        assert_eq!(revisions(&rows), (vec![2, 3, 5], 5));
    }
}
