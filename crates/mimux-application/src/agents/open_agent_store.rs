use anyhow::Context as _;
use mimux_models::agents::{
    AGENTS_MAX, AgentHostName, AgentStoreIncarnation, AgentSyncRevision, AgentThread, AgentTime,
};

use crate::{
    agents::agent_thread_store::{AgentStoreIdentity, AgentThreadReadStore, AgentThreadWriteStore},
    ports::app_db::{AppDb, AppDbReadTransaction as _, AppDbTransaction},
};

/// Bounds the threads a start restores; the registry holds at most [`AGENTS_MAX`] of them.
const AGENT_THREADS_RESTORED_MAX: usize = 4 * AGENTS_MAX;
/// Bounds the rows a rename reads at once while it gives them to the new name.
const AGENT_ROWS_RENAMED_PAGE_MAX: usize = 256;

#[derive(Debug)]
pub struct OpenAgentStore {
    /// This machine's name, as `[remote] name` configures it.
    pub host: AgentHostName,
    /// The incarnation the store takes when it starts another life.
    pub fresh_incarnation: AgentStoreIncarnation,
    /// When the store opens, which floors the epochs a rename mints.
    pub now: AgentTime,
}

#[derive(Debug)]
pub struct OpenedAgentStore {
    pub identity: AgentStoreIdentity,
    /// The host's threads that had not ended, oldest report first, the order that lets a later
    /// thread in a pane displace an earlier one as it restores.
    pub threads: Vec<AgentThread>,
}

/// Names the store after the host, then reads the host's threads that had not ended. A new or
/// imported database starts another incarnation, numbering after the rows the host already holds;
/// a renamed host starts another and gives its rows, renumbered at later epochs, to the new name.
#[cqrsy::command]
pub async fn execute(command: OpenAgentStore, db: &impl AppDb) -> anyhow::Result<OpenedAgentStore> {
    let store = db.agent_threads();
    let mut tx = db
        .begin_write()
        .await
        .context("starting the agent store's opening")?;
    let held = store.identity(&mut tx).await?;
    let identity = match &held {
        Some(held) if held.host == command.host => held.clone(),
        Some(held) => {
            let after = held
                .sync_rev
                .max(store.sync_rev_max(&command.host, &mut tx).await?);
            let sync_rev =
                rename(db, &held.host, &command.host, after, command.now, &mut tx).await?;
            AgentStoreIdentity {
                host: command.host,
                incarnation: command.fresh_incarnation,
                sync_rev,
            }
        }
        None => AgentStoreIdentity {
            sync_rev: store.sync_rev_max(&command.host, &mut tx).await?,
            host: command.host,
            incarnation: command.fresh_incarnation,
        },
    };
    if held.as_ref() == Some(&identity) {
        tx.rollback()
            .await
            .context("ending the agent store's opening")?;
    } else {
        store.put_identity(&identity, &mut tx).await?;
        tx.commit()
            .await
            .context("committing the agent store's identity")?;
    }
    let mut read = db.begin_read().await?;
    let mut threads = store
        .own_live_threads(&identity.host, AGENT_THREADS_RESTORED_MAX, &mut read)
        .await?;
    read.end().await?;
    threads.sort_by_key(|thread| thread.reported_at);
    Ok(OpenedAgentStore { identity, threads })
}

/// Gives the threads `from` holds and the reviews it wrote to `to`, at `now`, numbering them after
/// `after` in their order. Each takes a later epoch, which reopens a thread its review closed at
/// the version it had. Returns the last revision they took.
async fn rename<D: AppDb>(
    db: &D,
    from: &AgentHostName,
    to: &AgentHostName,
    mut sync_rev: AgentSyncRevision,
    now: AgentTime,
    tx: &mut D::Transaction,
) -> anyhow::Result<AgentSyncRevision> {
    let store = db.agent_threads();
    // Each page leaves `from`'s rows, so the loops end once none is left.
    loop {
        let page = store
            .held_threads_of_owner(from, AGENT_ROWS_RENAMED_PAGE_MAX, tx)
            .await?;
        if page.is_empty() {
            break;
        }
        for stored in page {
            let thread = stored.thread.renamed_to(to.clone(), now);
            sync_rev = sync_rev.next();
            store
                .put_thread(
                    &thread,
                    thread.settles_at(stored.review.as_ref()),
                    sync_rev,
                    tx,
                )
                .await?;
        }
    }
    loop {
        let page = store
            .held_reviews_of_author(from, AGENT_ROWS_RENAMED_PAGE_MAX, tx)
            .await?;
        if page.is_empty() {
            break;
        }
        for written in page {
            let review = written.review.renamed_to(to.clone(), now);
            sync_rev = sync_rev.next();
            store
                .put_review(&written.key, &review, sync_rev, tx)
                .await?;
        }
    }
    Ok(sync_rev)
}
