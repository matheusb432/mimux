use anyhow::Context;
use mimux_models::Profiles;
use thiserror::Error;

use super::persistence::load_profiles;
use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct GetProfiles;

#[derive(Debug, Error)]
pub enum GetProfilesError {
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Returns the ordered profiles.
#[cqrsy::query]
pub async fn execute(
    _query: GetProfiles,
    database: &impl AppDbStore,
) -> Result<Profiles, GetProfilesError> {
    let mut transaction = database
        .pool()
        .begin()
        .await
        .context("starting profile read transaction")?;
    let profiles = load_profiles(&mut transaction).await?;
    transaction
        .commit()
        .await
        .context("committing profile read transaction")?;
    Ok(profiles)
}
