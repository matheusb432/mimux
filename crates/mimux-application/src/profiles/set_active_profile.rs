use anyhow::Context;
use mimux_models::ProfileId;
use thiserror::Error;

use crate::database;

#[derive(Debug)]
pub struct SetActiveProfile {
    pub profile_id: ProfileId,
}

#[derive(Debug, Error)]
pub enum SetActiveProfileError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileId),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Selects an existing profile as active.
#[cqrsy::command]
pub async fn execute(
    command: SetActiveProfile,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), SetActiveProfileError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting active profile transaction")?;
    let result = sqlx::query!(
        r#"
        UPDATE profile_state
        SET active_profile_id = (
            SELECT profile_id
            FROM profile
            WHERE profile_id = ?1
        )
        WHERE profile_state_id = 1
          AND EXISTS (
            SELECT 1
            FROM profile
            WHERE profile_id = ?1
        )
        "#,
        command.profile_id.as_ref(),
    )
    .execute(&mut *transaction)
    .await
    .context("selecting active profile")?;
    if result.rows_affected() == 0 {
        return Err(SetActiveProfileError::ProfileNotFound(command.profile_id));
    }

    transaction
        .commit()
        .await
        .context("committing active profile transaction")?;
    Ok(())
}
