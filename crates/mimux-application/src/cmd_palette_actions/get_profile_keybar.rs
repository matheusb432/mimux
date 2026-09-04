use anyhow::Context;
use mimux_models::{ProfileId, ProfileKeybarConfiguration};
use sqlx::Acquire as _;
use thiserror::Error;

use super::decode_terminal_action_target;

#[derive(Debug)]
pub struct GetProfileKeybar {
    pub profile_id: ProfileId,
}

#[derive(Debug, Error)]
pub enum GetProfileKeybarError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileId),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::query]
pub async fn execute(
    query: GetProfileKeybar,
    connection: &mut sqlx::SqliteConnection,
) -> Result<ProfileKeybarConfiguration, GetProfileKeybarError> {
    let mut transaction = connection
        .begin()
        .await
        .context("starting profile keybar read transaction")?;
    let keybar = load_profile_keybar(&mut transaction, query.profile_id)
        .await?
        .ok_or(GetProfileKeybarError::ProfileNotFound(query.profile_id))?;
    transaction
        .commit()
        .await
        .context("committing profile keybar read transaction")?;
    Ok(keybar)
}

pub(super) async fn load_profile_keybar(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    profile_id: ProfileId,
) -> anyhow::Result<Option<ProfileKeybarConfiguration>> {
    let profile_exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM profile WHERE profile_id = ?1) AS `exists!: bool`",
        profile_id.as_ref(),
    )
    .fetch_one(&mut **transaction)
    .await
    .context("resolving profile keybar")?;
    if !profile_exists {
        return Ok(None);
    }
    let rows = sqlx::query!(
        r#"
        SELECT
            position AS "position!",
            cmd_palette_action_id,
            built_in_action
        FROM profile_keybar_action
        WHERE profile_id = ?1
        ORDER BY position
        "#,
        profile_id.as_ref(),
    )
    .fetch_all(&mut **transaction)
    .await
    .context("reading profile keybar actions")?;
    let mut placements = Vec::with_capacity(rows.len());
    for row in rows {
        let expected_position =
            i64::try_from(placements.len()).context("counting profile keybar actions")?;
        anyhow::ensure!(
            row.position == expected_position,
            "stored profile keybar has noncontiguous positions"
        );
        placements.push(decode_terminal_action_target(
            row.cmd_palette_action_id,
            row.built_in_action.as_deref(),
        )?);
    }
    ProfileKeybarConfiguration::try_new(placements)
        .context("validating stored profile keybar configuration")
        .map(Some)
}
