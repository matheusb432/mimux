use anyhow::Context;
use models::TabProfiles;
use thiserror::Error;

use super::persistence::load_tab_profiles;
use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct DeleteTabProfile {
    pub profile: String,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("profile not found: {name}")]
    ProfileNotFound { name: String },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Deletes a tab profile and compacts later profile positions.
#[cqrsy::command]
pub async fn execute(
    command: DeleteTabProfile,
    database: &impl AppDbStore,
) -> Result<TabProfiles, Error> {
    let mut transaction = database
        .begin_write()
        .await
        .context("starting tab profile delete transaction")?;
    let removed_position = sqlx::query_scalar!(
        "SELECT position FROM tab_profile WHERE name = ?1",
        command.profile,
    )
    .fetch_optional(&mut *transaction)
    .await
    .context("resolving tab profile to delete")?
    .ok_or_else(|| Error::ProfileNotFound {
        name: command.profile.clone(),
    })?;

    sqlx::query!("DELETE FROM tab_profile WHERE name = ?1", command.profile,)
        .execute(&mut *transaction)
        .await
        .context("deleting tab profile")?;

    let row_count = sqlx::query_scalar!("SELECT COUNT(*) FROM tab_profile")
        .fetch_one(&mut *transaction)
        .await
        .context("counting tab profiles after delete")?;
    let offset = row_count + 1;
    sqlx::query!(
        "UPDATE tab_profile SET position = position + ?1 WHERE position > ?2",
        offset,
        removed_position,
    )
    .execute(&mut *transaction)
    .await
    .context("moving later tab profiles to temporary positions")?;
    sqlx::query!(
        "UPDATE tab_profile \
         SET position = position - ?1 - 1 \
         WHERE position >= ?2 + ?1 + 1",
        offset,
        removed_position,
    )
    .execute(&mut *transaction)
    .await
    .context("compacting later tab profile positions")?;

    let config = load_tab_profiles(&mut transaction).await?;
    transaction
        .commit()
        .await
        .context("committing tab profile delete transaction")?;
    Ok(config)
}
