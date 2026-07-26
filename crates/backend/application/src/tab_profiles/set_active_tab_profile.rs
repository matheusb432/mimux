use anyhow::Context;
use models::TabProfiles;
use thiserror::Error;
use wire::SetActiveTabProfileRequest;

use super::persistence::load_tab_profiles;
use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct SetActiveTabProfile {
    pub request: SetActiveTabProfileRequest,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("profile not found: {name}")]
    ProfileNotFound { name: String },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Selects an existing tab profile as active.
#[cqrsy::command]
pub async fn execute(
    command: SetActiveTabProfile,
    database: &impl AppDbStore,
) -> Result<TabProfiles, Error> {
    let mut transaction = database
        .begin_write()
        .await
        .context("starting active tab profile transaction")?;
    let result = sqlx::query!(
        r#"
        UPDATE tab_profile_state
        SET tab_profile_id_active = (
            SELECT tab_profile_id
            FROM tab_profile
            WHERE name = ?1
        )
        WHERE tab_profile_state_id = 1
          AND EXISTS (
            SELECT 1
            FROM tab_profile
            WHERE name = ?1
        )
        "#,
        command.request.profile,
    )
    .execute(&mut *transaction)
    .await
    .context("selecting active tab profile")?;
    if result.rows_affected() == 0 {
        return Err(Error::ProfileNotFound {
            name: command.request.profile,
        });
    }

    let config = load_tab_profiles(&mut transaction).await?;
    transaction
        .commit()
        .await
        .context("committing active tab profile transaction")?;
    Ok(config)
}
