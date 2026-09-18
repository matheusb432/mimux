use anyhow::Context;
use mimux_models::{
    ProjectColor, ProjectIcon, ProjectId, project::terminal_tab_title::ProjectTerminalTabTitle,
};
use thiserror::Error;

use crate::{
    ports::app_db::{AppDb, AppDbTransaction},
    projects::project_store::ProjectWriteStore,
};

#[derive(Debug)]
pub struct SetProjectAppearance {
    pub project_id: ProjectId,
    pub icon: ProjectIcon,
    pub terminal_tab_title: ProjectTerminalTabTitle,
    pub color_override: Option<ProjectColor>,
}

#[derive(Debug, Error)]
pub enum SetProjectAppearanceError {
    #[error("project does not exist: {project_id}")]
    ProjectNotFound { project_id: ProjectId },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Sets the icon, color override, and terminal tab title for one project.
#[cqrsy::command]
pub async fn execute(
    command: SetProjectAppearance,
    db: &impl AppDb,
) -> Result<(), SetProjectAppearanceError> {
    let mut tx = db
        .begin_write()
        .await
        .context("starting project appearance update")?;
    if !db.projects().set_appearance(&command, &mut tx).await? {
        return Err(SetProjectAppearanceError::ProjectNotFound {
            project_id: command.project_id,
        });
    }
    tx.commit().await.context("committing project appearance")?;
    Ok(())
}
