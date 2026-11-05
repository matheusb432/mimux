//! The application database's agent threads, their reviews, and this host's store identity.

mod agent_thread_encoding;
pub mod agent_thread_store;

use anyhow::Context as _;
use mimux_models::agents::AgentStoreIncarnation;

/// A random incarnation for a store that starts another life.
pub fn random_incarnation() -> anyhow::Result<AgentStoreIncarnation> {
    let mut bytes = [0; 8];
    getrandom::fill(&mut bytes).context("generating an agent store incarnation")?;
    Ok(AgentStoreIncarnation::new(u64::from_be_bytes(bytes)))
}
