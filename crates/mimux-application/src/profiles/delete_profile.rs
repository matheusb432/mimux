use anyhow::Context;
use mimux_models::ProfileId;
use thiserror::Error;

use crate::database;

#[derive(Debug)]
pub struct DeleteProfile {
    pub profile_id: ProfileId,
}

#[derive(Debug, Error)]
pub enum DeleteProfileError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileId),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Deletes a profile and compacts later profile positions.
#[cqrsy::command]
pub async fn execute(
    command: DeleteProfile,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), DeleteProfileError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting profile delete transaction")?;
    let removed_position = sqlx::query_scalar!(
        "SELECT position FROM profile WHERE profile_id = ?1",
        command.profile_id.as_ref(),
    )
    .fetch_optional(&mut *transaction)
    .await
    .context("resolving profile to delete")?
    .ok_or(DeleteProfileError::ProfileNotFound(command.profile_id))?;

    sqlx::query!(
        "DELETE FROM profile WHERE profile_id = ?1",
        command.profile_id.as_ref(),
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
