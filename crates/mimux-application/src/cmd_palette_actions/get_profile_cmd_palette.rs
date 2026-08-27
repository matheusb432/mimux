use anyhow::Context;
use mimux_models::{ProfileCmdPalette, ProfileName};
use thiserror::Error;

use super::persistence::load_profile_cmd_palette;
use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct GetProfileCmdPalette {
    pub profile_name: ProfileName,
}

#[derive(Debug, Error)]
pub enum GetProfileCmdPaletteError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileName),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::query]
pub async fn execute(
    query: GetProfileCmdPalette,
    database: &impl AppDbStore,
) -> Result<ProfileCmdPalette, GetProfileCmdPaletteError> {
    let mut transaction = database
        .pool()
        .begin()
        .await
        .context("starting profile command palette read transaction")?;
    let cmd_palette = load_profile_cmd_palette(&mut transaction, &query.profile_name)
        .await?
        .ok_or_else(|| GetProfileCmdPaletteError::ProfileNotFound(query.profile_name.clone()))?;
    transaction
        .commit()
        .await
        .context("committing profile command palette read transaction")?;
    Ok(cmd_palette)
}
