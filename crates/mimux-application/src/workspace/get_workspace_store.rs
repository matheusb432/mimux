use anyhow::Context as _;

use super::store::{self, WorkspaceStoreIdentity};

#[derive(Debug)]
pub struct GetWorkspaceStore;

/// The workspace store's identity and the last change it committed, which a stream announces.
#[cqrsy::query]
pub async fn execute(
    _query: GetWorkspaceStore,
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<WorkspaceStoreIdentity> {
    store::identity(connection)
        .await?
        .context("the workspace store has not been opened")
}
