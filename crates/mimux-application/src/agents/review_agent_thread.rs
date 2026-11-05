use anyhow::Context as _;
use mimux_models::agents::{
    AgentHostName, AgentSyncRevision, AgentThreadKey, AgentThreadReview, AgentThreadReviewDecision,
    AgentThreadVersion, AgentTime,
};

use crate::{
    agents::agent_thread_store::{AgentStoreIdentity, AgentThreadWriteStore},
    ports::app_db::{AppDb, AppDbTransaction},
};

/// What the owner decides of a thread it reviewed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentThreadReviewChoice {
    /// Closed until new activity reopens it.
    Close,
    /// Kept open at its current version, so it neither stays closed nor settles while idle.
    Reopen,
}

#[derive(Debug)]
pub struct ReviewAgentThread {
    /// This machine, which writes the review.
    pub host: AgentHostName,
    pub key: AgentThreadKey,
    pub choice: AgentThreadReviewChoice,
    /// The version this machine's registry holds the thread at, newer than its stored row while
    /// the row waits to be stored.
    pub live_version: Option<AgentThreadVersion>,
    pub decided_at: AgentTime,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReviewedAgentThread {
    /// The sync revision the review took, or `None` when the held review already decided so.
    pub sync_rev: Option<AgentSyncRevision>,
}

#[derive(Debug, thiserror::Error)]
pub enum ReviewAgentThreadError {
    #[error("no host's row of the agent thread is known here")]
    NotFound,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Writes this host's review of a thread at its current version, whichever host owns it, unless
/// the held review already decides the same for that version. A review the owner's next activity
/// outdates reopens the thread there.
#[cqrsy::command]
pub async fn execute(
    command: ReviewAgentThread,
    db: &impl AppDb,
) -> Result<ReviewedAgentThread, ReviewAgentThreadError> {
    let store = db.agent_threads();
    let mut tx = db
        .begin_write()
        .await
        .context("starting an agent thread's review")?;
    let identity = store
        .identity(&mut tx)
        .await?
        .context("the agent store has not been opened")?;
    let thread = store.held_thread(&command.key, &mut tx).await?;
    let version = command
        .live_version
        .or_else(|| thread.as_ref().map(|thread| thread.version))
        .ok_or(ReviewAgentThreadError::NotFound)?;
    let held = store.review(&command.key, &mut tx).await?;
    let decision = match command.choice {
        AgentThreadReviewChoice::Close => AgentThreadReviewDecision::Closed(version),
        AgentThreadReviewChoice::Reopen => AgentThreadReviewDecision::Reopened(version),
    };
    if held
        .as_ref()
        .is_some_and(|held| decides_already(held.decision, decision))
    {
        return Ok(ReviewedAgentThread { sync_rev: None });
    }
    let review =
        AgentThreadReview::write(held.as_ref(), command.host, decision, command.decided_at);
    let sync_rev = identity.sync_rev.next();
    store
        .put_review(&command.key, &review, sync_rev, &mut tx)
        .await?;
    if let Some(thread) = &thread {
        store
            .put_settles_at(&command.key, thread.settles_at(Some(&review)), &mut tx)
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
        .context("committing an agent thread's review")?;
    Ok(ReviewedAgentThread {
        sync_rev: Some(sync_rev),
    })
}

/// Whether `held` decides the same as `wanted` for a version at least as new.
fn decides_already(held: AgentThreadReviewDecision, wanted: AgentThreadReviewDecision) -> bool {
    match (held, wanted) {
        (AgentThreadReviewDecision::Closed(held), AgentThreadReviewDecision::Closed(wanted))
        | (
            AgentThreadReviewDecision::Reopened(held),
            AgentThreadReviewDecision::Reopened(wanted),
        ) => held >= wanted,
        _ => false,
    }
}
