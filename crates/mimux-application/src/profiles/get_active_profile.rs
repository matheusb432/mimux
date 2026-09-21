use anyhow::Context;
use mimux_models::{Profile, ProfileId};
use sqlx::Acquire as _;
use thiserror::Error;

#[derive(Debug)]
pub struct GetActiveProfile;

#[derive(Debug, Error)]
pub enum GetActiveProfileError {
    #[error("no active profile")]
    NoActiveProfile,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Returns the currently active profile.
#[cqrsy::query]
pub async fn execute(
    _query: GetActiveProfile,
    connection: &mut sqlx::SqliteConnection,
) -> Result<Profile, GetActiveProfileError> {
    let mut transaction = connection
        .begin()
        .await
        .context("starting active profile read transaction")?;
    let profile = load_active_profile(&mut transaction).await?;
    transaction
        .commit()
        .await
        .context("committing active profile read transaction")?;
    Ok(profile)
}

async fn load_active_profile(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
) -> Result<Profile, GetActiveProfileError> {
    let profile_id = sqlx::query_scalar!(
        "SELECT active_profile_id FROM profile_state WHERE profile_state_id = 1"
    )
    .fetch_optional(&mut **transaction)
    .await
    .context("reading active profile identity")?
    .flatten()
    .ok_or(GetActiveProfileError::NoActiveProfile)?;
    let profile_id =
        ProfileId::try_new(profile_id).context("validating stored active profile identity")?;
    super::get_profile::load_profile(transaction, profile_id)
        .await?
        .ok_or(GetActiveProfileError::NoActiveProfile)
}
