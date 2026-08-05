use anyhow::Context;
use mimux_wire::SetProfileFileAccessRequest;
use thiserror::Error;

use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct SetProfileFileAccess {
    pub profile_name: String,
    pub request: SetProfileFileAccessRequest,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("profile not found: {profile_name}")]
    ProfileNotFound { profile_name: String },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Sets whether one profile can list every file in its active directory.
#[cqrsy::command]
pub async fn execute(
    command: SetProfileFileAccess,
    database: &impl AppDbStore,
) -> Result<(), Error> {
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
        command.profile_name,
        command.request.all_files_enabled,
    )
    .execute(&mut *transaction)
    .await
    .context("setting profile file access")?;
    if result.rows_affected() == 0 {
        return Err(Error::ProfileNotFound {
            profile_name: command.profile_name,
        });
    }

    transaction
        .commit()
        .await
        .context("committing profile file access transaction")?;
    Ok(())
}
