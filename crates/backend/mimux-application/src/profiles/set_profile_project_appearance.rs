use anyhow::Context;
use mimux_models::{ProjectAppearance, ProjectAppearanceError};
use mimux_wire::SetProfileProjectAppearanceRequest;
use thiserror::Error;

use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct SetProfileProjectAppearance {
    pub profile_name: String,
    pub project_session_name: String,
    pub request: SetProfileProjectAppearanceRequest,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    InvalidAppearance(#[from] ProjectAppearanceError),
    #[error("project \"{project_session_name}\" does not belong to profile \"{profile_name}\"")]
    ProjectNotFound {
        profile_name: String,
        project_session_name: String,
    },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Sets the icon and color for one project in one profile.
#[cqrsy::command]
pub async fn execute(
    command: SetProfileProjectAppearance,
    database: &impl AppDbStore,
) -> Result<(), Error> {
    let appearance = ProjectAppearance::try_new(command.request.icon, command.request.color)?;
    let icon = appearance.icon();
    let color = appearance.color();
    let mut transaction = database
        .begin_write()
        .await
        .context("starting project appearance transaction")?;
    let result = sqlx::query!(
        r#"
        UPDATE profile_project
        SET appearance_icon = ?3, appearance_color = ?4
        WHERE profile_id = (
            SELECT profile_id
            FROM profile
            WHERE name = ?1
        )
          AND project_session_name = ?2
        "#,
        command.profile_name,
        command.project_session_name,
        icon.as_str(),
        color.as_str(),
    )
    .execute(&mut *transaction)
    .await
    .context("setting project appearance")?;
    if result.rows_affected() == 0 {
        return Err(Error::ProjectNotFound {
            profile_name: command.profile_name,
            project_session_name: command.project_session_name,
        });
    }

    transaction
        .commit()
        .await
        .context("committing project appearance transaction")?;
    Ok(())
}
