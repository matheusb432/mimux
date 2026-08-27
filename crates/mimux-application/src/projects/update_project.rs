use mimux_models::{ProjectColor, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath};
use sqlx::error::ErrorKind;
use thiserror::Error;

use crate::ports::AppDbStore;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectColorChange {
    Unchanged,
    Set(ProjectColor),
    Clear,
}

#[derive(Debug)]
pub struct UpdateProject {
    pub project_id: ProjectId,
    pub display_name: Option<ProjectName>,
    pub directory: Option<ProjectPath>,
    pub mux_session_name: Option<ProjectMuxSessionName>,
    pub color: ProjectColorChange,
}

impl UpdateProject {
    #[must_use]
    pub const fn has_changes(&self) -> bool {
        self.display_name.is_some()
            || self.directory.is_some()
            || self.mux_session_name.is_some()
            || !matches!(self.color, ProjectColorChange::Unchanged)
    }
}

#[derive(Debug, Error)]
pub enum UpdateProjectError {
    #[error("project not found: {project_id}")]
    NotFound { project_id: ProjectId },
    #[error("project metadata conflicts with another project")]
    Conflict,
    #[error("project update contains no changes")]
    NoChanges,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Updates selected project metadata without renaming or moving multiplexer sessions.
#[cqrsy::command]
pub async fn execute(
    command: UpdateProject,
    database: &impl AppDbStore,
) -> Result<(), UpdateProjectError> {
    if !command.has_changes() {
        return Err(UpdateProjectError::NoChanges);
    }

    let display_name = command.display_name.as_ref().map(AsRef::<str>::as_ref);
    let directory = command.directory.as_ref().map(ToString::to_string);
    let mux_session_name = command.mux_session_name.as_ref().map(AsRef::<str>::as_ref);
    let (update_color, color) = match command.color {
        ProjectColorChange::Unchanged => (false, None),
        ProjectColorChange::Set(color) => (true, Some(color.to_string())),
        ProjectColorChange::Clear => (true, None),
    };
    let result = sqlx::query!(
        r#"
        UPDATE project
        SET
            display_name = CASE WHEN ?2 THEN ?3 ELSE display_name END,
            directory = CASE WHEN ?4 THEN ?5 ELSE directory END,
            mux_session_name = CASE WHEN ?6 THEN ?7 ELSE mux_session_name END,
            color = CASE WHEN ?8 THEN ?9 ELSE color END
        WHERE project_id = ?1
        "#,
        command.project_id.as_ref(),
        display_name.is_some(),
        display_name,
        directory.is_some(),
        directory,
        mux_session_name.is_some(),
        mux_session_name,
        update_color,
        color,
    )
    .execute(database.pool())
    .await;

    match result {
        Ok(result) if result.rows_affected() == 0 => Err(UpdateProjectError::NotFound {
            project_id: command.project_id,
        }),
        Ok(_) => Ok(()),
        Err(error)
            if error.as_database_error().is_some_and(|database_error| {
                database_error.kind() == ErrorKind::UniqueViolation
            }) =>
        {
            Err(UpdateProjectError::Conflict)
        }
        Err(error) => Err(anyhow::Error::new(error).context("updating project").into()),
    }
}
