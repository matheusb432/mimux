use anyhow::Context;
use mimux_models::{ProfileFileFilter, ProfileName};
use thiserror::Error;

use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct SetProfileFileFilter {
    pub profile_name: ProfileName,
    pub file_filter: ProfileFileFilter,
}

#[derive(Debug, Error)]
pub enum SetProfileFileFilterError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileName),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Sets one profile's saved Files filter.
#[cqrsy::command]
pub async fn execute(
    command: SetProfileFileFilter,
    database: &impl AppDbStore,
) -> Result<(), SetProfileFileFilterError> {
    let mut transaction = database
        .begin_write()
        .await
        .context("starting profile file filter transaction")?;
    let result = sqlx::query!(
        r#"
        UPDATE profile
        SET file_filter = ?2
        WHERE name = ?1
        "#,
        command.profile_name.as_str(),
        command.file_filter.as_str(),
    )
    .execute(&mut *transaction)
    .await
    .context("setting profile file filter")?;
    if result.rows_affected() == 0 {
        return Err(SetProfileFileFilterError::ProfileNotFound(
            command.profile_name,
        ));
    }

    transaction
        .commit()
        .await
        .context("committing profile file filter transaction")?;
    Ok(())
}
