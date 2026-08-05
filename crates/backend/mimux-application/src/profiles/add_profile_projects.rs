use anyhow::Context;
use mimux_models::{SessionName, SessionNameError};
use mimux_wire::AddProfileProjectsRequest;
use thiserror::Error;

use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct AddProfileProjects {
    pub profile_name: String,
    pub request: AddProfileProjectsRequest,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("no profile named \"{0}\"")]
    ProfileNotFound(String),
    #[error("invalid terminal session name: {value}")]
    InvalidProject {
        value: String,
        #[source]
        source: SessionNameError,
    },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Appends the given projects to the named profile, skipping ones it already has.
#[cqrsy::command]
pub async fn execute(command: AddProfileProjects, database: &impl AppDbStore) -> Result<(), Error> {
    let project_session_names = command
        .request
        .project_session_names
        .into_iter()
        .map(|value| {
            SessionName::try_new(value.clone())
                .map(|project_session_name| project_session_name.as_ref().to_string())
                .map_err(|source| Error::InvalidProject { value, source })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut transaction = database
        .begin_write()
        .await
        .context("starting profile projects append transaction")?;
    let profile_id = sqlx::query_scalar!(
        r#"
        SELECT profile_id
        FROM profile
        WHERE name = ?1
        "#,
        command.profile_name,
    )
    .fetch_optional(&mut *transaction)
    .await
    .context("resolving profile for project append")?
    .ok_or_else(|| Error::ProfileNotFound(command.profile_name.clone()))?;

    for project_session_name in &project_session_names {
        sqlx::query!(
            r#"
            INSERT INTO profile_project (profile_id, project_session_name, position)
            SELECT ?1, ?2, COALESCE(MAX(position), -1) + 1
            FROM profile_project
            WHERE profile_id = ?1
            ON CONFLICT (profile_id, project_session_name) DO NOTHING
            "#,
            profile_id,
            project_session_name,
        )
        .execute(&mut *transaction)
        .await
        .context("appending project to profile")?;
    }

    transaction
        .commit()
        .await
        .context("committing profile projects append transaction")?;
    Ok(())
}
