#![cfg(test)]
#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

//! Agent threads through the application's store operations and the SQLite store.

use std::path::Path;

use mimux_application::{
    agents::{
        agent_thread_store::{
            AgentStoreIdentity, AgentSyncRevisionRange, AgentThreadReadStore as _,
            StoredAgentThread,
        },
        get_agent_sync_cursor::{self, GetAgentSyncCursor},
        get_agent_thread::{self, GetAgentThread},
        get_agent_thread_history::{self, GetAgentThreadHistory},
        list_agent_sync_rows::{self, ListAgentSyncRows},
        list_closed_agent_threads::{self, ListClosedAgentThreads},
        merge_agent_sync_rows::{self, MergeAgentSyncRows},
        open_agent_store::{self, OpenAgentStore},
        review_agent_thread::{
            self, AgentThreadReviewChoice, ReviewAgentThread, ReviewAgentThreadError,
        },
        save_agent_threads::{self, SaveAgentThreads},
    },
    ports::app_db::{AppDb as _, AppDbReadTransaction as _},
};
use mimux_infra::app_db::SqliteAppDb;
use mimux_models::{
    SessionName,
    agents::{
        AGENT_THREAD_SETTLE_AFTER, AGENT_THREADS_CLOSED_SHOWN, AgentActivity,
        AgentActivityRevision, AgentClosedThreadsCursor, AgentClosedThreadsPage,
        AgentContextTokens, AgentContextUse, AgentConversationId, AgentHarness, AgentHostName,
        AgentHostSync, AgentOwnerEpoch, AgentPending, AgentQuestion, AgentQuestions,
        AgentStoreIncarnation, AgentSubagent, AgentSubagentId, AgentSubagentStop,
        AgentSubagentType, AgentSubagents, AgentSyncCursor, AgentSyncRevision, AgentSyncRow,
        AgentSyncRowContent, AgentSyncRows, AgentTaskId, AgentTaskIds, AgentText, AgentThread,
        AgentThreadEnd, AgentThreadEndReason, AgentThreadKey, AgentThreadPeers, AgentThreadReview,
        AgentThreadReviewDecision, AgentThreadReviewState, AgentThreadSearch, AgentThreadVersion,
        AgentTime, AgentWorkingDirectory, ClaudeHome,
    },
    terminal_activity::TerminalPaneId,
};

async fn database(root: &Path) -> (SqliteAppDb, sqlx::SqlitePool) {
    let pool = mimux_infra::db::build_runtime_pool(&mimux_infra::db::database_path_in(root))
        .await
        .unwrap();
    (SqliteAppDb::new(pool.clone()), pool)
}

fn host(name: &str) -> AgentHostName {
    AgentHostName::try_new(name.to_owned()).unwrap()
}

fn key(conversation: &str) -> AgentThreadKey {
    AgentThreadKey {
        harness: AgentHarness::ClaudeCode,
        conversation: AgentConversationId::try_new(conversation.to_owned()).unwrap(),
    }
}

fn at(micros: i64) -> AgentTime {
    AgentTime::from_unix_micros(micros)
}

fn version(owner_epoch: u64, activity_revision: u64) -> AgentThreadVersion {
    AgentThreadVersion {
        owner_epoch: AgentOwnerEpoch::new(owner_epoch),
        activity_revision: AgentActivityRevision::new(activity_revision),
    }
}

/// A done thread `owner` holds, whose turn started and last activity were at `last`.
fn thread(owner: &str, conversation: &str, last: i64) -> AgentThread {
    AgentThread {
        key: key(conversation),
        owner: host(owner),
        version: version(0, 1),
        session: None,
        pane: TerminalPaneId::new(1),
        working_directory: None,
        claude_home: None,
        title: None,
        tasks: AgentTaskIds::default(),
        activity: AgentActivity::Done(None),
        typed_answer: None,
        turn_started_at: Some(at(last)),
        activity_changed_at: at(last),
        reported_at: at(last),
        context: None,
        context_tokens: None,
        subagents: AgentSubagents::default(),
        first_seen_at: at(last),
        ended: None,
    }
}

async fn open(db: &SqliteAppDb, name: &str, incarnation: u64) -> AgentStoreIdentity {
    open_agent_store::execute(
        OpenAgentStore {
            host: host(name),
            fresh_incarnation: AgentStoreIncarnation::new(incarnation),
            now: at(0),
        },
        db,
    )
    .await
    .unwrap()
    .identity
}

async fn save(db: &SqliteAppDb, name: &str, threads: Vec<AgentThread>) -> AgentSyncRevision {
    save_agent_threads::execute(
        SaveAgentThreads {
            host: host(name),
            threads,
        },
        db,
    )
    .await
    .unwrap()
    .sync_rev
}

async fn stored(db: &SqliteAppDb, conversation: &str) -> StoredAgentThread {
    get_agent_thread::execute(
        GetAgentThread {
            key: key(conversation),
        },
        db,
    )
    .await
    .unwrap()
    .unwrap()
}

/// Each stored thread's owner, sync revision, and settling instant, by conversation.
async fn thread_rows(pool: &sqlx::SqlitePool) -> Vec<(String, String, i64, Option<i64>)> {
    sqlx::query_as(
        "SELECT conversation_id, owner_host, sync_rev, settles_at FROM agent_thread \
         ORDER BY conversation_id",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn review_sync_revs(pool: &sqlx::SqlitePool) -> Vec<(String, String, i64)> {
    sqlx::query_as(
        "SELECT conversation_id, author_host, sync_rev FROM agent_thread_review \
         ORDER BY conversation_id",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

fn settles(last: i64) -> i64 {
    at(last)
        .saturating_add(AGENT_THREAD_SETTLE_AFTER)
        .unix_micros()
}

#[tokio::test]
async fn a_stored_thread_reads_back_with_every_durable_field() {
    let directory = tempfile::tempdir().unwrap();
    let (db, _) = database(directory.path()).await;
    open(&db, "tower", 1).await;
    let subagent = |id: &str| AgentSubagentId::try_new(id.to_owned()).unwrap();
    let text = |raw: &str| AgentText::try_new(raw.to_owned()).unwrap();
    let question = AgentQuestion::try_new(
        Some(text("Peas")),
        text("Which peas?"),
        true,
        vec![text("Early"), text("Late")],
    )
    .unwrap()
    .with_descriptions(vec![Some(text("Sown in March")), None])
    .unwrap()
    .with_option_previews();
    let waiting = AgentThread {
        version: version(3, 41),
        session: Some(SessionName::try_new("orchard".to_owned()).unwrap()),
        pane: TerminalPaneId::new(7),
        working_directory: Some(
            AgentWorkingDirectory::try_new("/work/orchard".to_owned()).unwrap(),
        ),
        claude_home: Some(ClaudeHome::try_new("/home/dev/.claude-alt".to_owned()).unwrap()),
        title: Some(text("Plant the orchard")),
        tasks: AgentTaskIds::try_new(vec![AgentTaskId::try_new("MUX-0345".to_owned()).unwrap()])
            .unwrap(),
        activity: AgentActivity::Waiting(AgentPending::Questions(
            AgentQuestions::try_new(vec![question]).unwrap(),
        )),
        typed_answer: Some(mimux_models::agents::AgentTypedAnswer::new(at(99))),
        turn_started_at: Some(at(90)),
        context: Some(AgentContextUse::try_new(42).unwrap()),
        context_tokens: Some(AgentContextTokens::new(84_000)),
        subagents: AgentSubagents::new(
            [
                AgentSubagent {
                    id: subagent("a"),
                    agent_type: AgentSubagentType::from_text("general-purpose"),
                },
                AgentSubagent {
                    id: subagent("b"),
                    agent_type: None,
                },
            ],
            [AgentSubagentStop {
                id: subagent("c"),
                at: at(97),
            }],
            Some(at(95)),
        ),
        first_seen_at: at(10),
        ..thread("tower", "waiting", 100)
    };
    let ended = AgentThread {
        activity: AgentActivity::Errored(mimux_models::agents::AgentFailure {
            kind: text("rate_limit"),
            message: None,
        }),
        ended: Some(AgentThreadEnd {
            at: at(200),
            reason: AgentThreadEndReason::ShellReturned,
        }),
        ..thread("tower", "ended", 150)
    };
    save(&db, "tower", vec![waiting.clone(), ended.clone()]).await;

    assert_eq!(stored(&db, "waiting").await.thread, waiting);
    assert_eq!(stored(&db, "ended").await.thread, ended);
}

#[tokio::test]
async fn a_thread_stored_before_stop_times_stops_its_subagents_at_its_last_report() {
    let directory = tempfile::tempdir().unwrap();
    let (db, pool) = database(directory.path()).await;
    open(&db, "tower", 1).await;
    let stop = |micros| AgentSubagentStop {
        id: AgentSubagentId::try_new("c".to_owned()).unwrap(),
        at: at(micros),
    };
    let delegated = AgentThread {
        subagents: AgentSubagents::new([], [stop(97)], None),
        ..thread("tower", "delegated", 100)
    };
    save(&db, "tower", vec![delegated]).await;
    sqlx::query("UPDATE agent_thread SET state = json_remove(state, '$.subagents.stopped_at')")
        .execute(&pool)
        .await
        .unwrap();

    let restored = stored(&db, "delegated").await.thread;
    assert_eq!(
        restored.subagents.stopped().collect::<Vec<_>>(),
        [&stop(100)]
    );
}

#[tokio::test]
async fn saves_replace_each_threads_row_at_ever_later_sync_revisions() {
    let directory = tempfile::tempdir().unwrap();
    let (db, pool) = database(directory.path()).await;
    open(&db, "tower", 1).await;
    let first = save(&db, "tower", vec![thread("tower", "a", 1)]).await;
    let mut working = thread("tower", "a", 2);
    working.activity = AgentActivity::Working;
    let second = save(&db, "tower", vec![working.clone(), thread("tower", "b", 3)]).await;
    let third = save(&db, "tower", vec![working.clone()]).await;

    assert_eq!(
        [first, second, third].map(AgentSyncRevision::get),
        [1, 3, 4]
    );
    assert_eq!(
        thread_rows(&pool).await,
        [
            ("a".to_owned(), "tower".to_owned(), 4, None),
            ("b".to_owned(), "tower".to_owned(), 3, Some(settles(3))),
        ]
    );
    assert_eq!(stored(&db, "a").await.thread, working);
    // The series continues across restarts.
    assert_eq!(open(&db, "tower", 2).await.sync_rev, third);
}

#[tokio::test]
async fn an_idle_thread_settles_a_week_after_its_activity_and_a_clear_closes_it_once() {
    let directory = tempfile::tempdir().unwrap();
    let (db, pool) = database(directory.path()).await;
    open(&db, "tower", 1).await;
    let cleared = AgentThread {
        version: version(1, 6),
        ended: Some(AgentThreadEnd {
            at: at(50),
            reason: AgentThreadEndReason::Clear,
        }),
        ..thread("tower", "cleared", 40)
    };
    let mut ended = thread("tower", "ended", 40);
    ended.ended = Some(AgentThreadEnd {
        at: at(60),
        reason: AgentThreadEndReason::PaneClosed,
    });
    save(&db, "tower", vec![cleared.clone(), ended]).await;
    save(&db, "tower", vec![cleared.clone()]).await;

    let closing = AgentThreadReview::write(
        None,
        host("tower"),
        AgentThreadReviewDecision::Closed(version(1, 6)),
        at(50),
    );
    assert_eq!(stored(&db, "cleared").await.review, Some(closing));
    assert_eq!(stored(&db, "ended").await.review, None);
    assert_eq!(
        thread_rows(&pool).await,
        [
            ("cleared".to_owned(), "tower".to_owned(), 4, Some(50)),
            ("ended".to_owned(), "tower".to_owned(), 3, Some(settles(60))),
        ]
    );
    // The review took the series' first revision, and saving the closed thread again wrote none.
    assert_eq!(
        review_sync_revs(&pool).await,
        [("cleared".to_owned(), "tower".to_owned(), 1)]
    );
}

#[tokio::test]
async fn an_exit_after_a_finished_turn_closes_its_thread_and_one_mid_turn_leaves_it_to_review() {
    let directory = tempfile::tempdir().unwrap();
    let (db, _pool) = database(directory.path()).await;
    open(&db, "tower", 1).await;
    let exited = |conversation: &str, activity: AgentActivity| AgentThread {
        version: version(1, 3),
        activity,
        ended: Some(AgentThreadEnd {
            at: at(50),
            reason: AgentThreadEndReason::SessionEnd,
        }),
        ..thread("tower", conversation, 40)
    };
    save(
        &db,
        "tower",
        vec![
            exited(
                "finished",
                AgentActivity::Done(Some(mimux_models::agents::AgentTurnEnding::Answered)),
            ),
            exited("interrupted", AgentActivity::Working),
        ],
    )
    .await;

    assert_eq!(
        stored(&db, "finished").await.review,
        Some(AgentThreadReview::write(
            None,
            host("tower"),
            AgentThreadReviewDecision::Closed(version(1, 3)),
            at(50),
        ))
    );
    assert_eq!(stored(&db, "interrupted").await.review, None);
}

#[tokio::test]
async fn a_renamed_host_takes_its_rows_at_fresh_revisions_in_a_new_incarnation() {
    let directory = tempfile::tempdir().unwrap();
    let (db, pool) = database(directory.path()).await;
    let first = open(&db, "tower", 1).await;
    let mut cleared = thread("tower", "a", 1);
    cleared.ended = Some(AgentThreadEnd {
        at: at(2),
        reason: AgentThreadEndReason::Clear,
    });
    save(&db, "tower", vec![cleared, thread("tower", "b", 3)]).await;
    // Reopening under the same name keeps the incarnation.
    assert_eq!(open(&db, "tower", 9).await.incarnation, first.incarnation);

    let renamed_at = at(1_700_000_000 * 1_000_000);
    let renamed = open_agent_store::execute(
        OpenAgentStore {
            host: host("atlas"),
            fresh_incarnation: AgentStoreIncarnation::new(2),
            now: renamed_at,
        },
        &db,
    )
    .await
    .unwrap();

    assert_eq!(
        renamed.identity,
        AgentStoreIdentity {
            host: host("atlas"),
            incarnation: AgentStoreIncarnation::new(2),
            sync_rev: AgentSyncRevision::new(6),
        }
    );
    // Later epochs let the new name's rows outrank the old name's on peers, though it sorts
    // lower; the cleared thread's review closed its old version, so it settles from its end.
    assert_eq!(
        renamed.threads,
        [AgentThread {
            owner: host("atlas"),
            version: version(1_700_000_000, 1),
            ..thread("tower", "b", 3)
        }]
    );
    assert_eq!(
        thread_rows(&pool).await,
        [
            ("a".to_owned(), "atlas".to_owned(), 4, Some(settles(2))),
            ("b".to_owned(), "atlas".to_owned(), 5, Some(settles(3))),
        ]
    );
    assert_eq!(
        stored(&db, "a").await.thread.version,
        version(1_700_000_000, 1)
    );
    assert_eq!(
        review_sync_revs(&pool).await,
        [("a".to_owned(), "atlas".to_owned(), 6)]
    );
    assert_eq!(
        stored(&db, "a").await.review.unwrap().epoch.get(),
        1_700_000_000
    );
}

#[tokio::test]
async fn an_exported_database_opens_in_a_new_incarnation_with_its_threads_and_revisions() {
    let directory = tempfile::tempdir().unwrap();
    let (db, pool) = database(&directory.path().join("source")).await;
    let source = open(&db, "tower", 1).await;
    save(
        &db,
        "tower",
        vec![thread("tower", "a", 1), thread("tower", "b", 2)],
    )
    .await;
    pool.close().await;
    let snapshot = directory.path().join("snapshot.db");
    mimux_infra::snapshot::export_database_snapshot(
        &mimux_infra::db::database_path_in(&directory.path().join("source")),
        &snapshot,
    )
    .await
    .unwrap();
    let imported = directory.path().join("imported");
    std::fs::create_dir_all(imported.join("mimux")).unwrap();
    std::fs::copy(&snapshot, mimux_infra::db::database_path_in(&imported)).unwrap();

    let (db, _) = database(&imported).await;
    let reopened = open_agent_store::execute(
        OpenAgentStore {
            host: host("tower"),
            fresh_incarnation: AgentStoreIncarnation::new(2),
            now: at(0),
        },
        &db,
    )
    .await
    .unwrap();

    assert_ne!(source.incarnation, reopened.identity.incarnation);
    assert_eq!(reopened.identity.sync_rev, AgentSyncRevision::new(2));
    assert_eq!(reopened.threads.len(), 2);
}

async fn merge(
    db: &SqliteAppDb,
    peer: &str,
    rows: Vec<(u64, AgentSyncRowContent)>,
    through: u64,
) -> merge_agent_sync_rows::MergedAgentSyncRows {
    let rows = rows
        .into_iter()
        .map(|(sync_rev, content)| AgentSyncRow {
            sync_rev: AgentSyncRevision::new(sync_rev),
            content,
        })
        .collect();
    merge_agent_sync_rows::execute(
        MergeAgentSyncRows {
            host: host("tower"),
            peer: host(peer),
            incarnation: AgentStoreIncarnation::new(7),
            rows: AgentSyncRows::try_new(rows, AgentSyncRevision::new(through)).unwrap(),
            synced_at: at(1),
        },
        db,
    )
    .await
    .unwrap()
}

fn review_of(
    conversation: &str,
    author: &str,
    decision: AgentThreadReviewDecision,
) -> AgentSyncRowContent {
    AgentSyncRowContent::Review {
        key: key(conversation),
        review: AgentThreadReview::write(None, host(author), decision, at(500)),
    }
}

#[tokio::test]
async fn a_peers_rows_merge_once_and_move_its_cursor_and_rows_it_does_not_own_are_refused() {
    let directory = tempfile::tempdir().unwrap();
    let (db, pool) = database(directory.path()).await;
    open(&db, "tower", 1).await;
    let pulled = AgentThread {
        version: version(0, 3),
        ..thread("gus", "a", 100)
    };
    let rows = || {
        vec![
            (4, AgentSyncRowContent::Thread(Box::new(pulled.clone()))),
            (
                5,
                review_of("a", "gus", AgentThreadReviewDecision::Closed(version(0, 3))),
            ),
            (
                6,
                AgentSyncRowContent::Thread(Box::new(thread("atlas", "b", 1))),
            ),
        ]
    };
    let first = merge(&db, "gus", rows(), 9).await;
    assert!(first.changed);
    assert_eq!(first.rejected, 1);
    assert_eq!(first.taken.len(), 1);
    assert_eq!(first.taken[0].1.owner, host("gus"));
    assert_eq!(
        thread_rows(&pool).await,
        [("a".to_owned(), "gus".to_owned(), 4, Some(500))]
    );
    let cursor = get_agent_sync_cursor::execute(GetAgentSyncCursor { peer: host("gus") }, &db)
        .await
        .unwrap();
    assert_eq!(
        cursor,
        Some(AgentSyncCursor {
            incarnation: AgentStoreIncarnation::new(7),
            sync_rev: AgentSyncRevision::new(9),
        })
    );

    let again = merge(&db, "gus", rows(), 9).await;
    assert!(!again.changed);
    assert_eq!(again.taken, []);
    assert_eq!(stored(&db, "a").await.thread, pulled);
}

#[tokio::test]
async fn a_claim_takes_a_hosts_row_and_its_save_of_the_older_state_is_left_unstored() {
    let directory = tempfile::tempdir().unwrap();
    let (db, pool) = database(directory.path()).await;
    open(&db, "tower", 1).await;
    save(&db, "tower", vec![thread("tower", "a", 1)]).await;
    let claimed = AgentThread {
        version: version(1, 1),
        ..thread("gus", "a", 2)
    };
    let merged = merge(
        &db,
        "gus",
        vec![(3, AgentSyncRowContent::Thread(Box::new(claimed.clone())))],
        3,
    )
    .await;
    assert_eq!(merged.taken[0].1.epoch, AgentOwnerEpoch::new(1));
    assert_eq!(stored(&db, "a").await.thread, claimed);

    let mut stale = thread("tower", "a", 5);
    stale.version = version(0, 4);
    let saved = save_agent_threads::execute(
        SaveAgentThreads {
            host: host("tower"),
            threads: vec![stale],
        },
        &db,
    )
    .await
    .unwrap();
    assert_eq!(saved.moved.len(), 1);
    assert_eq!(thread_rows(&pool).await[0].1, "gus");
}

#[tokio::test]
async fn a_review_closes_any_hosts_thread_at_its_version_once_and_takes_a_sync_revision() {
    let directory = tempfile::tempdir().unwrap();
    let (db, pool) = database(directory.path()).await;
    open(&db, "tower", 1).await;
    merge(
        &db,
        "gus",
        vec![(
            3,
            AgentSyncRowContent::Thread(Box::new(thread("gus", "a", 10))),
        )],
        3,
    )
    .await;
    let review = |choice| {
        review_agent_thread::execute(
            ReviewAgentThread {
                host: host("tower"),
                key: key("a"),
                choice,
                live_version: None,
                decided_at: at(20),
            },
            &db,
        )
    };
    let closed = review(AgentThreadReviewChoice::Close).await.unwrap();
    assert_eq!(closed.sync_rev, Some(AgentSyncRevision::new(1)));
    assert_eq!(
        review(AgentThreadReviewChoice::Close)
            .await
            .unwrap()
            .sync_rev,
        None
    );
    assert_eq!(thread_rows(&pool).await[0].3, Some(20));
    assert_eq!(
        review_sync_revs(&pool).await,
        [("a".to_owned(), "tower".to_owned(), 1)]
    );

    let reopened = review(AgentThreadReviewChoice::Reopen).await.unwrap();
    assert_eq!(reopened.sync_rev, Some(AgentSyncRevision::new(2)));
    assert_eq!(thread_rows(&pool).await[0].3, None);
    assert_eq!(stored(&db, "a").await.review.unwrap().epoch.get(), 2);

    let missing = review_agent_thread::execute(
        ReviewAgentThread {
            host: host("tower"),
            key: key("unknown"),
            choice: AgentThreadReviewChoice::Close,
            live_version: None,
            decided_at: at(20),
        },
        &db,
    )
    .await;
    assert!(matches!(missing, Err(ReviewAgentThreadError::NotFound)));
}

#[tokio::test]
async fn a_hosts_rows_page_in_revision_order_within_the_committed_range() {
    let directory = tempfile::tempdir().unwrap();
    let (db, _) = database(directory.path()).await;
    open(&db, "tower", 1).await;
    let mut cleared = thread("tower", "a", 1);
    cleared.ended = Some(AgentThreadEnd {
        at: at(2),
        reason: AgentThreadEndReason::Clear,
    });
    save(&db, "tower", vec![cleared, thread("tower", "b", 3)]).await;
    merge(
        &db,
        "gus",
        vec![(
            9,
            AgentSyncRowContent::Thread(Box::new(thread("gus", "c", 4))),
        )],
        9,
    )
    .await;
    let page = |after, through| {
        list_agent_sync_rows::execute(
            ListAgentSyncRows {
                host: host("tower"),
                range: AgentSyncRevisionRange {
                    after: AgentSyncRevision::new(after),
                    through: AgentSyncRevision::new(through),
                },
            },
            &db,
        )
    };
    let all = page(0, 3).await.unwrap();
    let kinds: Vec<_> = all
        .rows()
        .iter()
        .map(|row| match &row.content {
            AgentSyncRowContent::Thread(thread) => {
                (row.sync_rev.get(), thread.key.conversation.to_string())
            }
            AgentSyncRowContent::Review { key, .. } => (
                row.sync_rev.get(),
                format!("review of {}", key.conversation),
            ),
        })
        .collect();
    assert_eq!(
        kinds,
        [
            (1, "review of a".to_owned()),
            (2, "a".to_owned()),
            (3, "b".to_owned())
        ]
    );
    assert_eq!(all.through(), AgentSyncRevision::new(3));
    let later = page(2, 3).await.unwrap();
    assert_eq!(later.rows().len(), 1);
    assert_eq!(page(3, 3).await.unwrap().rows(), []);
}

/// A thread of `owner`'s that closed at `closed_at` by its review.
fn closed_thread(
    owner: &str,
    conversation: &str,
    closed_at: i64,
) -> Vec<(u64, AgentSyncRowContent)> {
    vec![
        (
            1,
            AgentSyncRowContent::Thread(Box::new(thread(owner, conversation, closed_at - 1))),
        ),
        (
            2,
            AgentSyncRowContent::Review {
                key: key(conversation),
                review: AgentThreadReview::write(
                    None,
                    host(owner),
                    AgentThreadReviewDecision::Closed(version(0, 1)),
                    at(closed_at),
                ),
            },
        ),
    ]
}

#[tokio::test]
async fn closed_history_pages_stay_put_while_threads_close() {
    let directory = tempfile::tempdir().unwrap();
    let (db, _) = database(directory.path()).await;
    open(&db, "tower", 1).await;
    for (conversation, closed_at) in [("a", 10), ("b", 20), ("c", 20), ("d", 30), ("e", 40)] {
        merge(&db, "gus", closed_thread("gus", conversation, closed_at), 2).await;
    }
    let peers = AgentThreadPeers {
        host: host("tower"),
        peers: Vec::new(),
    };
    let page = |after: Option<AgentClosedThreadsCursor>| {
        list_closed_agent_threads::execute(
            ListClosedAgentThreads {
                peers: peers.clone(),
                search: None,
                after,
                limit: 2,
                now: at(1_000),
            },
            &db,
        )
    };
    let names = |page: &AgentClosedThreadsPage| {
        page.threads
            .iter()
            .map(|listing| listing.thread.key.conversation.to_string())
            .collect::<Vec<_>>()
    };
    let first = page(None).await.unwrap();
    assert_eq!(names(&first), ["e", "d"]);
    assert!(first.threads.iter().all(|listing| listing.stale));

    // Threads that close meanwhile are newer than every page already read.
    merge(&db, "gus", closed_thread("gus", "f", 50), 2).await;
    let second = page(first.next.clone()).await.unwrap();
    assert_eq!(names(&second), ["b", "c"]);
    let third = page(second.next.clone()).await.unwrap();
    assert_eq!(names(&third), ["a"]);
    assert_eq!(third.next, None);

    let history = get_agent_thread_history::execute(
        GetAgentThreadHistory {
            peers: peers.clone(),
            now: at(1_000),
        },
        &db,
    )
    .await
    .unwrap();
    assert_eq!(history.history.closed.len(), 6);
    assert_eq!(history.history.hosts[1].host, host("gus"));
    assert!(!history.history.hosts[1].closed_unlisted);
    assert_eq!(history.next_change_at, None);
}

/// A closed thread of `owner`'s in `session`, titled `title`, linking `tasks`.
fn closed_described(
    owner: &str,
    conversation: &str,
    closed_at: i64,
    (session, title, tasks): (&str, &str, &[&str]),
) -> Vec<(u64, AgentSyncRowContent)> {
    let mut rows = closed_thread(owner, conversation, closed_at);
    let AgentSyncRowContent::Thread(thread) = &mut rows[0].1 else {
        return rows;
    };
    thread.session = Some(SessionName::try_new(session.to_owned()).unwrap());
    thread.title = Some(AgentText::try_new(title.to_owned()).unwrap());
    thread.tasks = AgentTaskIds::try_new(
        tasks
            .iter()
            .map(|task| AgentTaskId::try_new((*task).to_owned()).unwrap())
            .collect(),
    )
    .unwrap();
    rows
}

#[tokio::test]
async fn a_search_finds_closed_threads_by_session_title_project_host_and_task_and_pages_them() {
    let directory = tempfile::tempdir().unwrap();
    let (db, pool) = database(directory.path()).await;
    open(&db, "tower", 1).await;
    sqlx::query(
        "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
         VALUES ('ORC', 'Orchard', '/projects/orchard', 'orchard')",
    )
    .execute(&pool)
    .await
    .unwrap();
    for (conversation, closed_at, described) in [
        ("a", 10, ("orchard", "prune 100 hedges", &["MUX-0101"][..])),
        ("b", 20, ("orchard-2", "water 100% of trees", &[][..])),
        ("c", 30, ("scratch", "fix_the gate", &["PWF-0007"][..])),
        ("d", 40, ("orchard-02", "nothing", &[][..])),
    ] {
        merge(
            &db,
            "gus",
            closed_described("gus", conversation, closed_at, described),
            2,
        )
        .await;
    }
    merge(
        &db,
        "atlas",
        closed_described("atlas", "e", 50, ("misc", "notes", &[])),
        2,
    )
    .await;
    merge(&db, "gus", closed_thread("gus", "untitled", 5), 2).await;
    let peers = AgentThreadPeers {
        host: host("tower"),
        peers: Vec::new(),
    };
    let found = |text: &str, after: Option<AgentClosedThreadsCursor>| {
        let peers = peers.clone();
        let db = &db;
        let search = AgentThreadSearch::parse(text).unwrap();
        async move {
            let page = list_closed_agent_threads::execute(
                ListClosedAgentThreads {
                    peers,
                    search,
                    after,
                    limit: 2,
                    now: at(1_000),
                },
                db,
            )
            .await
            .unwrap();
            let names: Vec<_> = page
                .threads
                .iter()
                .map(|listing| listing.thread.key.conversation.to_string())
                .collect();
            (names, page.next)
        }
    };

    assert_eq!(found("SCRATCH", None).await.0, ["c"]);
    assert_eq!(found("hedges", None).await.0, ["a"]);
    assert_eq!(found("atlas", None).await.0, ["e"]);
    assert_eq!(found("pwf-0007", None).await.0, ["c"]);
    // The project owns its canonical session and its indexed ones, not a zero-padded index.
    let (orchard, next) = found("orch", None).await;
    assert_eq!(orchard, ["d", "b"]);
    assert_eq!(found("orchard", next).await.0, ["a"]);
    let (project_only, _) = found("Orchard gus", None).await;
    assert_eq!(project_only, ["d", "b"]);
    // Every word must be found, and LIKE wildcards match only themselves.
    assert_eq!(found("orchard hedges", None).await.0, ["a"]);
    assert_eq!(found("gus nowhere", None).await.0, Vec::<String>::new());
    assert_eq!(found("100%", None).await.0, ["b"]);
    assert_eq!(found("f_x", None).await.0, Vec::<String>::new());
    assert_eq!(found("fix_", None).await.0, ["c"]);
    assert_eq!(found("", None).await.0, ["e", "d"]);
}

#[tokio::test]
async fn the_history_tells_which_hosts_hold_closed_threads_older_than_it_lists() {
    let directory = tempfile::tempdir().unwrap();
    let (db, _) = database(directory.path()).await;
    open(&db, "tower", 1).await;
    let mut cleared = thread("tower", "t", 99);
    cleared.ended = Some(AgentThreadEnd {
        at: at(100),
        reason: AgentThreadEndReason::Clear,
    });
    save(&db, "tower", vec![cleared]).await;
    merge(&db, "atlas", closed_thread("atlas", "a", 50), 2).await;
    let peers = AgentThreadPeers {
        host: host("tower"),
        peers: vec![(host("gus"), AgentHostSync::Synced)],
    };
    let unlisted = || async {
        let read = get_agent_thread_history::execute(
            GetAgentThreadHistory {
                peers: peers.clone(),
                now: at(1_000),
            },
            &db,
        )
        .await
        .unwrap();
        read.history
            .hosts
            .iter()
            .map(|listed| (listed.host.to_string(), listed.closed_unlisted))
            .collect::<Vec<_>>()
    };
    // With tower's and atlas's, exactly as many closed threads as the history lists.
    let gus_listed = i64::try_from(AGENT_THREADS_CLOSED_SHOWN - 2).unwrap();
    for closed_at in 13..13 + gus_listed {
        merge(
            &db,
            "gus",
            closed_thread("gus", &format!("g{closed_at}"), closed_at),
            2,
        )
        .await;
    }
    let all_listed = [
        ("tower".to_owned(), false),
        ("gus".to_owned(), false),
        ("atlas".to_owned(), false),
    ];
    assert_eq!(unlisted().await, all_listed);

    for closed_at in 10..=12 {
        merge(
            &db,
            "gus",
            closed_thread("gus", &format!("g{closed_at}"), closed_at),
            2,
        )
        .await;
    }
    assert_eq!(
        unlisted().await,
        [
            ("tower".to_owned(), false),
            ("gus".to_owned(), true),
            ("atlas".to_owned(), false),
        ]
    );
}

#[tokio::test]
async fn the_history_lists_threads_not_closed_and_when_the_next_one_settles() {
    let directory = tempfile::tempdir().unwrap();
    let (db, _) = database(directory.path()).await;
    open(&db, "tower", 1).await;
    let mut working = thread("tower", "working", 300);
    working.activity = AgentActivity::Working;
    save(
        &db,
        "tower",
        vec![
            working,
            thread("tower", "done", 200),
            thread("tower", "old", 100),
        ],
    )
    .await;
    let now = at(100).saturating_add(AGENT_THREAD_SETTLE_AFTER);
    let read = get_agent_thread_history::execute(
        GetAgentThreadHistory {
            peers: AgentThreadPeers {
                host: host("tower"),
                peers: Vec::new(),
            },
            now,
        },
        &db,
    )
    .await
    .unwrap();
    let unclosed: Vec<_> = read
        .history
        .unclosed
        .iter()
        .map(|listing| (listing.thread.key.conversation.to_string(), listing.state))
        .collect();
    assert_eq!(
        unclosed,
        [
            ("working".to_owned(), AgentThreadReviewState::Open),
            ("done".to_owned(), AgentThreadReviewState::AwaitingReview),
        ]
    );
    assert_eq!(read.history.closed.len(), 1);
    assert!(!read.history.hosts[0].closed_unlisted);
    assert_eq!(
        read.next_change_at,
        Some(at(200).saturating_add(AGENT_THREAD_SETTLE_AFTER))
    );
}

#[tokio::test]
async fn a_read_keeps_listing_a_thread_unclosed_while_a_review_closes_it() {
    let directory = tempfile::tempdir().unwrap();
    let (db, _) = database(directory.path()).await;
    open(&db, "tower", 1).await;
    save(&db, "tower", vec![thread("tower", "a", 10)]).await;
    let store = db.agent_threads();
    let now = at(20);
    let listed = |threads: Vec<StoredAgentThread>| -> Vec<String> {
        threads
            .into_iter()
            .map(|stored| stored.thread.key.conversation.to_string())
            .collect()
    };

    let mut read = db.begin_read().await.unwrap();
    let unclosed = store.unclosed_threads(now, 8, &mut read).await.unwrap();
    review_agent_thread::execute(
        ReviewAgentThread {
            host: host("tower"),
            key: key("a"),
            choice: AgentThreadReviewChoice::Close,
            live_version: None,
            decided_at: now,
        },
        &db,
    )
    .await
    .unwrap();
    let closed = store
        .closed_threads(now, None, None, 8, &mut read)
        .await
        .unwrap();
    read.end().await.unwrap();
    assert_eq!(listed(unclosed), ["a"]);
    assert_eq!(closed, []);

    let mut read = db.begin_read().await.unwrap();
    let unclosed = store.unclosed_threads(now, 8, &mut read).await.unwrap();
    let closed = store
        .closed_threads(now, None, None, 8, &mut read)
        .await
        .unwrap();
    read.end().await.unwrap();
    assert_eq!(listed(unclosed), Vec::<String>::new());
    assert_eq!(
        listed(closed.into_iter().map(|closed| closed.stored).collect()),
        ["a"]
    );
}
