use anyhow::Context;
use mimux_models::ProfileName;
use thiserror::Error;

use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct DeleteProfile {
    pub profile_name: ProfileName,
}

#[derive(Debug, Error)]
pub enum DeleteProfileError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileName),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Deletes a profile and compacts later profile positions.
#[cqrsy::command]
pub async fn execute(
    command: DeleteProfile,
    database: &impl AppDbStore,
) -> Result<(), DeleteProfileError> {
    let mut transaction = database
        .begin_write()
        .await
        .context("starting profile delete transaction")?;
    let removed_position = sqlx::query_scalar!(
        "SELECT position FROM profile WHERE name = ?1",
        command.profile_name.as_str(),
    )
    .fetch_optional(&mut *transaction)
    .await
    .context("resolving profile to delete")?
    .ok_or_else(|| DeleteProfileError::ProfileNotFound(command.profile_name.clone()))?;

    sqlx::query!(
        "DELETE FROM profile WHERE name = ?1",
        command.profile_name.as_str(),
    )
    .execute(&mut *transaction)
    .await
    .context("deleting profile")?;

    let row_count = sqlx::query_scalar!("SELECT COUNT(*) FROM profile")
        .fetch_one(&mut *transaction)
        .await
        .context("counting profiles after delete")?;
    let offset = row_count + 1;
    sqlx::query!(
        "UPDATE profile SET position = position + ?1 WHERE position > ?2",
        offset,
        removed_position,
    )
    .execute(&mut *transaction)
    .await
    .context("moving later profiles to temporary positions")?;
    sqlx::query!(
        "UPDATE profile \
         SET position = position - ?1 - 1 \
         WHERE position >= ?2 + ?1 + 1",
        offset,
        removed_position,
    )
    .execute(&mut *transaction)
    .await
    .context("compacting later profile positions")?;

    transaction
        .commit()
        .await
        .context("committing profile delete transaction")?;
    Ok(())
}
