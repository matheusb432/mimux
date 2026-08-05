use anyhow::Context;
use mimux_wire::SetActiveProfileRequest;
use thiserror::Error;

use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct SetActiveProfile {
    pub request: SetActiveProfileRequest,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("profile not found: {profile_name}")]
    ProfileNotFound { profile_name: String },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Selects an existing profile as active.
#[cqrsy::command]
pub async fn execute(command: SetActiveProfile, database: &impl AppDbStore) -> Result<(), Error> {
    let mut transaction = database
        .begin_write()
        .await
        .context("starting active profile transaction")?;
    let result = sqlx::query!(
        r#"
        UPDATE profile_state
        SET active_profile_id = (
            SELECT profile_id
            FROM profile
            WHERE name = ?1
        )
        WHERE profile_state_id = 1
          AND EXISTS (
            SELECT 1
            FROM profile
            WHERE name = ?1
        )
        "#,
        command.request.profile_name,
    )
    .execute(&mut *transaction)
    .await
    .context("selecting active profile")?;
    if result.rows_affected() == 0 {
        return Err(Error::ProfileNotFound {
            profile_name: command.request.profile_name,
        });
    }

    transaction
        .commit()
        .await
        .context("committing active profile transaction")?;
    Ok(())
}
