//! The replica store in SQLite. Its tables carry the `replica_` prefix, and each module's
//! migrations give every replicated table triggers that insert into `replica_touch`, which
//! stamps the record's version and its place in the change sequence on every write, whichever
//! connection makes it. The triggers stay inert until the store opens and while a peer's page
//! applies. [`capture`] reads the convention back for each module's capture tests.

pub mod capture;
mod store;

use anyhow::Context as _;
use mimux_replica_models::ReplicaStoreIncarnation;
pub use store::SqliteReplicaStore;

/// A random incarnation for a replica store that starts another life.
pub fn random_incarnation() -> anyhow::Result<ReplicaStoreIncarnation> {
    let mut bytes = [0; 8];
    getrandom::fill(&mut bytes).context("generating a replica store incarnation")?;
    Ok(ReplicaStoreIncarnation::new(u64::from_be_bytes(bytes)))
}
