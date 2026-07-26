use anyhow::Context;
use models::TabProfiles;
use thiserror::Error;

use super::persistence::load_tab_profiles;
use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct GetTabProfiles;

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Returns the ordered tab-profile configuration.
#[cqrsy::query]
pub async fn execute(
    _query: GetTabProfiles,
    database: &impl AppDbStore,
) -> Result<TabProfiles, Error> {
    let mut transaction = database
        .pool()
        .begin()
        .await
        .context("starting tab profile read transaction")?;
    let config = load_tab_profiles(&mut transaction).await?;
    transaction
        .commit()
        .await
        .context("committing tab profile read transaction")?;
    Ok(config)
}
