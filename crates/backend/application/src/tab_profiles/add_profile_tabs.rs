use anyhow::Context;
use models::{SessionName, SessionNameError, TabProfiles};
use thiserror::Error;
use wire::AddProfileTabsRequest;

use super::persistence::load_tab_profiles;
use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct AddProfileTabs {
    pub profile: String,
    pub request: AddProfileTabsRequest,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("no profile named \"{0}\"")]
    ProfileNotFound(String),
    #[error("invalid terminal session name: {value}")]
    InvalidTab {
        value: String,
        #[source]
        source: SessionNameError,
    },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Appends the given tabs to the named profile, skipping ones it already has.
#[cqrsy::command]
pub async fn execute(
    command: AddProfileTabs,
    database: &impl AppDbStore,
) -> Result<TabProfiles, Error> {
    let tabs = command
        .request
        .tabs
        .into_iter()
        .map(|value| {
            SessionName::try_new(value.clone())
                .map(|name| name.as_ref().to_string())
                .map_err(|source| Error::InvalidTab { value, source })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut transaction = database
        .begin_write()
        .await
        .context("starting profile tabs append transaction")?;
    let tab_profile_id = sqlx::query_scalar!(
        r#"
        SELECT tab_profile_id
        FROM tab_profile
        WHERE name = ?1
        "#,
        command.profile,
    )
    .fetch_optional(&mut *transaction)
    .await
    .context("resolving profile for tab append")?
    .ok_or_else(|| Error::ProfileNotFound(command.profile.clone()))?;

    for tab in &tabs {
        sqlx::query!(
            r#"
            INSERT INTO tab_profile_tab (tab_profile_id, session_name, position)
            SELECT ?1, ?2, COALESCE(MAX(position), -1) + 1
            FROM tab_profile_tab
            WHERE tab_profile_id = ?1
            ON CONFLICT (tab_profile_id, session_name) DO NOTHING
            "#,
            tab_profile_id,
            tab,
        )
        .execute(&mut *transaction)
        .await
        .context("appending tab to profile")?;
    }

    let config = load_tab_profiles(&mut transaction).await?;
    transaction
        .commit()
        .await
        .context("committing profile tabs append transaction")?;
    Ok(config)
}
