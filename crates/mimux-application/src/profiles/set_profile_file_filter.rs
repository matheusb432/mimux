use anyhow::Context;
use mimux_models::{ProfileFileFilter, ProfileId};
use thiserror::Error;

use crate::database;

#[derive(Debug)]
pub struct SetProfileFileFilter {
    pub profile_id: ProfileId,
    pub file_filter: ProfileFileFilter,
}

#[derive(Debug, Error)]
pub enum SetProfileFileFilterError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileId),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Sets one profile's saved Files filter.
#[cqrsy::command]
pub async fn execute(
    command: SetProfileFileFilter,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), SetProfileFileFilterError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting profile file filter transaction")?;
    let result = sqlx::query!(
        r#"
        UPDATE profile
        SET file_filter = ?2
        WHERE profile_id = ?1
        "#,
        command.profile_id.as_ref(),
        command.file_filter.as_str(),
    )
    .execute(&mut *transaction)
    .await
    .context("setting profile file filter")?;
    if result.rows_affected() == 0 {
        return Err(SetProfileFileFilterError::ProfileNotFound(
            command.profile_id,
        ));
    }

    transaction
        .commit()
        .await
        .context("committing profile file filter transaction")?;
    Ok(())
}
