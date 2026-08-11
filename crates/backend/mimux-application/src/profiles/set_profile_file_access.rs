use anyhow::Context;
use mimux_models::ProfileName;
use thiserror::Error;

use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct SetProfileFileAccess {
    pub profile_name: ProfileName,
    pub all_files_enabled: bool,
}

#[derive(Debug, Error)]
pub enum SetProfileFileAccessError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileName),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Sets whether one profile can list every file in its active directory.
#[cqrsy::command]
pub async fn execute(
    command: SetProfileFileAccess,
    database: &impl AppDbStore,
) -> Result<(), SetProfileFileAccessError> {
    let mut transaction = database
        .begin_write()
        .await
        .context("starting profile file access transaction")?;
    let result = sqlx::query!(
        r#"
        UPDATE profile
        SET all_files_enabled = ?2
        WHERE name = ?1
        "#,
        command.profile_name.as_str(),
        command.all_files_enabled,
    )
    .execute(&mut *transaction)
    .await
    .context("setting profile file access")?;
    if result.rows_affected() == 0 {
        return Err(SetProfileFileAccessError::ProfileNotFound(
            command.profile_name,
        ));
    }

    transaction
        .commit()
        .await
        .context("committing profile file access transaction")?;
    Ok(())
}
