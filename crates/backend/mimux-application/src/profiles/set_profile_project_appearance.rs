use anyhow::Context;
use mimux_models::{ProfileName, ProjectColor, ProjectIcon, ProjectId};
use thiserror::Error;

use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct SetProfileProjectAppearance {
    pub profile_name: ProfileName,
    pub project_id: ProjectId,
    pub icon: ProjectIcon,
    pub color_override: Option<ProjectColor>,
}

#[derive(Debug, Error)]
pub enum SetProfileProjectAppearanceError {
    #[error("project \"{project_id}\" does not belong to profile \"{profile_name}\"")]
    ProjectNotFound {
        profile_name: ProfileName,
        project_id: ProjectId,
    },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Sets the icon and color for one project in one profile.
#[cqrsy::command]
pub async fn execute(
    command: SetProfileProjectAppearance,
    database: &impl AppDbStore,
) -> Result<(), SetProfileProjectAppearanceError> {
    let color_override = command.color_override.map(|color| color.to_string());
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
          AND project_id = ?2
        "#,
        command.profile_name.as_str(),
        command.project_id.as_ref(),
        command.icon.as_str(),
        color_override,
    )
    .execute(&mut *transaction)
    .await
    .context("setting project appearance")?;
    if result.rows_affected() == 0 {
        return Err(SetProfileProjectAppearanceError::ProjectNotFound {
            profile_name: command.profile_name,
            project_id: command.project_id,
        });
    }

    transaction
        .commit()
        .await
        .context("committing project appearance transaction")?;
    Ok(())
}
