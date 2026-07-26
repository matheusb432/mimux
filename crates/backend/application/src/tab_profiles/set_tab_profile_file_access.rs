use anyhow::Context;
use models::TabProfiles;
use thiserror::Error;
use wire::SetTabProfileFileAccessRequest;

use super::persistence::load_tab_profiles;
use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct SetTabProfileFileAccess {
    pub profile: String,
    pub request: SetTabProfileFileAccessRequest,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("profile not found: {name}")]
    ProfileNotFound { name: String },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Sets whether one tab profile can list every file in its active directory.
#[cqrsy::command]
pub async fn execute(
    command: SetTabProfileFileAccess,
    database: &impl AppDbStore,
) -> Result<TabProfiles, Error> {
    let mut transaction = database
        .begin_write()
        .await
        .context("starting tab profile file access transaction")?;
    let result = sqlx::query!(
        r#"
        UPDATE tab_profile
        SET all_files_enabled = ?2
        WHERE name = ?1
        "#,
        command.profile,
        command.request.all_files_enabled,
    )
    .execute(&mut *transaction)
    .await
    .context("setting tab profile file access")?;
    if result.rows_affected() == 0 {
        return Err(Error::ProfileNotFound {
            name: command.profile,
        });
    }

    let config = load_tab_profiles(&mut transaction).await?;
    transaction
        .commit()
        .await
        .context("committing tab profile file access transaction")?;
    Ok(config)
}
