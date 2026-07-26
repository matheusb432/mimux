use anyhow::Context;
use models::TabProfiles;
use thiserror::Error;

use super::persistence::load_tab_profiles;
use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct DeleteTabProfileTab {
    pub profile: String,
    pub tab: String,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("tab not found: {profile}/{tab}")]
    TabNotFound { profile: String, tab: String },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Deletes one profile tab and compacts later tab positions.
#[cqrsy::command]
pub async fn execute(
    command: DeleteTabProfileTab,
    database: &impl AppDbStore,
) -> Result<TabProfiles, Error> {
    let mut transaction = database
        .begin_write()
        .await
        .context("starting tab delete transaction")?;
    let row = sqlx::query!(
        r#"
        SELECT
            tab_profile.tab_profile_id AS "tab_profile_id!",
            tab_profile_tab.position AS "position!"
        FROM tab_profile
        JOIN tab_profile_tab
          ON tab_profile_tab.tab_profile_id = tab_profile.tab_profile_id
        WHERE tab_profile.name = ?1
          AND tab_profile_tab.session_name = ?2
        "#,
        command.profile,
        command.tab,
    )
    .fetch_optional(&mut *transaction)
    .await
    .context("resolving tab to delete")?
    .ok_or_else(|| Error::TabNotFound {
        profile: command.profile.clone(),
        tab: command.tab.clone(),
    })?;

    sqlx::query!(
        "DELETE FROM tab_profile_tab \
         WHERE tab_profile_id = ?1 AND session_name = ?2",
        row.tab_profile_id,
        command.tab,
    )
    .execute(&mut *transaction)
    .await
    .context("deleting tab profile tab")?;

    let row_count = sqlx::query_scalar!(
        "SELECT COUNT(*) FROM tab_profile_tab WHERE tab_profile_id = ?1",
        row.tab_profile_id,
    )
    .fetch_one(&mut *transaction)
    .await
    .context("counting tabs after delete")?;
    let offset = row_count + 1;
    sqlx::query!(
        "UPDATE tab_profile_tab \
         SET position = position + ?1 \
         WHERE tab_profile_id = ?2 AND position > ?3",
        offset,
        row.tab_profile_id,
        row.position,
    )
    .execute(&mut *transaction)
    .await
    .context("moving later tabs to temporary positions")?;
    sqlx::query!(
        "UPDATE tab_profile_tab \
         SET position = position - ?1 - 1 \
         WHERE tab_profile_id = ?2 AND position >= ?3 + ?1 + 1",
        offset,
        row.tab_profile_id,
        row.position,
    )
    .execute(&mut *transaction)
    .await
    .context("compacting later tab positions")?;

    let config = load_tab_profiles(&mut transaction).await?;
    transaction
        .commit()
        .await
        .context("committing tab delete transaction")?;
    Ok(config)
}
