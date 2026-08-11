use anyhow::Context;
use mimux_models::Profiles;
use thiserror::Error;

use super::persistence::load_profiles;
use crate::ports::{AppDbStore, ProjectClient};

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
    projects: &impl ProjectClient,
) -> Result<Profiles, GetProfilesError> {
    let projects = projects.list_projects().await.unwrap_or_default();
    let mut transaction = database
        .pool()
        .begin()
        .await
        .context("starting profile read transaction")?;
    let profiles = load_profiles(&mut transaction, &projects).await?;
    transaction
        .commit()
        .await
        .context("committing profile read transaction")?;
    Ok(profiles)
}
