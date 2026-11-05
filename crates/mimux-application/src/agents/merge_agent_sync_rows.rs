use anyhow::Context as _;
use mimux_models::agents::{
    AgentHostName, AgentRowMerge, AgentStoreIncarnation, AgentSyncCursor, AgentSyncRevision,
    AgentSyncRowContent, AgentSyncRows, AgentThread, AgentThreadKey, AgentThreadOwnership,
    AgentThreadReview, AgentTime,
};

use crate::{
    agents::agent_thread_store::AgentThreadWriteStore,
    ports::app_db::{AppDb, AppDbTransaction},
};

#[derive(Debug)]
pub struct MergeAgentSyncRows {
    /// This machine.
    pub host: AgentHostName,
    /// The host that sent the rows, as it announced itself.
    pub peer: AgentHostName,
    /// The incarnation of the peer's store the rows belong to.
    pub incarnation: AgentStoreIncarnation,
    pub rows: AgentSyncRows,
    pub synced_at: AgentTime,
}

#[derive(Debug, Default)]
pub struct MergedAgentSyncRows {
    /// The threads whose rows the peer's replaced, with the peer's ownership of them: a thread
    /// this machine runs leaves its registry once a claim outranks it.
    pub taken: Vec<(AgentThreadKey, AgentThreadOwnership)>,
    /// Rows the peer does not own, which only their owner sends.
    pub rejected: usize,
    /// Whether any stored thread or review changed.
    pub changed: bool,
}

/// Merges a peer's rows and records the cursor they leave this host at, in one transaction,
/// writing only the rows the merge takes that differ from those held. A thread row the peer's
/// replaces, or a review it takes, also moves the thread's settling instant.
#[cqrsy::command]
pub async fn execute(
    command: MergeAgentSyncRows,
    db: &impl AppDb,
) -> anyhow::Result<MergedAgentSyncRows> {
    anyhow::ensure!(
        command.peer != command.host,
        "{} cannot merge rows from itself",
        command.host
    );
    let store = db.agent_threads();
    let mut tx = db
        .begin_write()
        .await
        .context("starting the merge of a peer's agent rows")?;
    let mut merged = MergedAgentSyncRows::default();
    let through = command.rows.through();
    for row in command.rows.into_rows() {
        let merge = match row.content {
            AgentSyncRowContent::Thread(thread) => {
                merge_thread(&store, &thread, row.sync_rev, &command.peer, &mut tx).await?
            }
            AgentSyncRowContent::Review { key, review } => {
                merge_review(&store, &key, &review, row.sync_rev, &command.peer, &mut tx).await?
            }
        };
        match merge {
            RowMerged::Rejected => merged.rejected += 1,
            RowMerged::Unchanged => {}
            RowMerged::Review => merged.changed = true,
            RowMerged::Thread(key, ownership) => {
                merged.changed = true;
                merged.taken.push((key, ownership));
            }
        }
    }
    store
        .put_sync_peer(
            &command.peer,
            AgentSyncCursor {
                incarnation: command.incarnation,
                sync_rev: through,
            },
            command.synced_at,
            &mut tx,
        )
        .await?;
    tx.commit()
        .await
        .context("committing the merge of a peer's agent rows")?;
    Ok(merged)
}

enum RowMerged {
    Rejected,
    Unchanged,
    Thread(AgentThreadKey, AgentThreadOwnership),
    Review,
}

async fn merge_thread<Tx>(
    store: &impl AgentThreadWriteStore<Tx>,
    pulled: &AgentThread,
    sync_rev: AgentSyncRevision,
    peer: &AgentHostName,
    tx: &mut Tx,
) -> anyhow::Result<RowMerged> {
    let held = store.held_thread(&pulled.key, tx).await?;
    match AgentThread::merge_pulled(held.as_ref(), pulled, peer) {
        AgentRowMerge::Rejected => return Ok(RowMerged::Rejected),
        AgentRowMerge::Kept => return Ok(RowMerged::Unchanged),
        AgentRowMerge::Taken if held.as_ref() == Some(pulled) => {
            return Ok(RowMerged::Unchanged);
        }
        AgentRowMerge::Taken => {}
    }
    let review = store.review(&pulled.key, tx).await?;
    store
        .put_thread(pulled, pulled.settles_at(review.as_ref()), sync_rev, tx)
        .await?;
    Ok(RowMerged::Thread(pulled.key.clone(), pulled.ownership()))
}

async fn merge_review<Tx>(
    store: &impl AgentThreadWriteStore<Tx>,
    key: &AgentThreadKey,
    pulled: &AgentThreadReview,
    sync_rev: AgentSyncRevision,
    peer: &AgentHostName,
    tx: &mut Tx,
) -> anyhow::Result<RowMerged> {
    let held = store.review(key, tx).await?;
    match AgentThreadReview::merge_pulled(held.as_ref(), pulled, peer) {
        AgentRowMerge::Rejected => return Ok(RowMerged::Rejected),
        AgentRowMerge::Kept => return Ok(RowMerged::Unchanged),
        AgentRowMerge::Taken if held.as_ref() == Some(pulled) => {
            return Ok(RowMerged::Unchanged);
        }
        AgentRowMerge::Taken => {}
    }
    store.put_review(key, pulled, sync_rev, tx).await?;
    if let Some(thread) = store.held_thread(key, tx).await? {
        store
            .put_settles_at(key, thread.settles_at(Some(pulled)), tx)
            .await?;
    }
    Ok(RowMerged::Review)
}
