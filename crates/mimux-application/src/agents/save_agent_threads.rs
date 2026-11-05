use anyhow::Context as _;
use mimux_models::agents::{
    AgentHostName, AgentSyncRevision, AgentThread, AgentThreadKey, AgentThreadOwnership,
    AgentThreadReview, AgentThreadReviewDecision,
};

use crate::{
    agents::agent_thread_store::{AgentStoreIdentity, AgentThreadWriteStore},
    ports::app_db::{AppDb, AppDbTransaction},
};

#[derive(Debug)]
pub struct SaveAgentThreads {
    pub host: AgentHostName,
    /// The host's threads, as its registry drained them.
    pub threads: Vec<AgentThread>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SavedAgentThreads {
    /// The last sync revision the host's rows took, this batch's included.
    pub sync_rev: AgentSyncRevision,
    /// The threads left unsaved because another host's claim took their rows, with that claim,
    /// which the host's registry yields them to.
    pub moved: Vec<(AgentThreadKey, AgentThreadOwnership)>,
}

/// Stores the host's threads in one transaction, each at the host's next sync revision with the
/// instant it counts as closed, and closes each that `/clear` ended with the host's review. A
/// thread whose row another host's claim took since the registry held it, and outranks the
/// host's, stays as that host stored it.
#[cqrsy::command]
pub async fn execute(
    command: SaveAgentThreads,
    db: &impl AppDb,
) -> anyhow::Result<SavedAgentThreads> {
    let store = db.agent_threads();
    let mut tx = db
        .begin_write()
        .await
        .context("starting the agent threads' save")?;
    let identity = store
        .identity(&mut tx)
        .await?
        .context("the agent store has not been opened")?;
    anyhow::ensure!(
        identity.host == command.host,
        "the agent store names its host {}, not {}",
        identity.host,
        command.host
    );
    let mut sync_rev = identity.sync_rev;
    let mut moved = Vec::new();
    for thread in &command.threads {
        anyhow::ensure!(
            thread.owner == command.host,
            "{} holds the thread to save, not {}",
            thread.owner,
            command.host
        );
        if let Some(held) = store.thread_ownership(&thread.key, &mut tx).await?
            && !held.yields_to(&thread.ownership())
        {
            moved.push((thread.key.clone(), held));
            continue;
        }
        let held = store.review(&thread.key, &mut tx).await?;
        let review = match closing_review(thread, held.as_ref(), &command.host) {
            Some(review) => {
                sync_rev = sync_rev.next();
                store
                    .put_review(&thread.key, &review, sync_rev, &mut tx)
                    .await?;
                Some(review)
            }
            None => held,
        };
        sync_rev = sync_rev.next();
        store
            .put_thread(
                thread,
                thread.settles_at(review.as_ref()),
                sync_rev,
                &mut tx,
            )
            .await?;
    }
    store
        .put_identity(
            &AgentStoreIdentity {
                sync_rev,
                ..identity
            },
            &mut tx,
        )
        .await?;
    tx.commit()
        .await
        .context("committing the agent threads' save")?;
    Ok(SavedAgentThreads { sync_rev, moved })
}

/// The review by `host` that closes a thread `/clear` ended, unless the held review already closes
/// its version.
fn closing_review(
    thread: &AgentThread,
    held: Option<&AgentThreadReview>,
    host: &AgentHostName,
) -> Option<AgentThreadReview> {
    let end = thread.ended.filter(|end| end.reason.closes_thread())?;
    let closed = held.is_some_and(|held| {
        matches!(held.decision, AgentThreadReviewDecision::Closed(version) if version >= thread.version)
    });
    (!closed).then(|| {
        AgentThreadReview::write(
            held,
            host.clone(),
            AgentThreadReviewDecision::Closed(thread.version),
            end.at,
        )
    })
}
