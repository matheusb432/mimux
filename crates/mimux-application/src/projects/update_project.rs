use anyhow::Context as _;
use mimux_models::{ProjectChanges, ProjectId, ProjectUpdateWarnings};
use thiserror::Error;

use crate::{
    ports::app_db::{AppDb, AppDbTransaction},
    profile_terminal_tabs::project_terminal_tab_store::ProjectTerminalTabStore,
    projects::project_store::{ProjectWriteError, ProjectWriteStore},
};

#[derive(Debug)]
pub struct UpdateProject {
    pub project_id: ProjectId,
    pub changes: ProjectChanges,
    pub acknowledged_warnings: ProjectUpdateWarnings,
}

impl UpdateProject {
    #[must_use]
    pub fn unacknowledged_warnings(&self) -> ProjectUpdateWarnings {
        ProjectUpdateWarnings::derive(&self.changes)
            .unacknowledged(self.acknowledged_warnings.as_slice())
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
    #[error("project update warnings were not acknowledged: {warnings:?}")]
    WarningsUnacknowledged { warnings: ProjectUpdateWarnings },
    #[error("selected terminal layout was not found")]
    TerminalLayoutNotFound,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Replaces the selected project metadata fields without renaming or moving multiplexer sessions.
#[cqrsy::command]
pub async fn execute(command: UpdateProject, db: &impl AppDb) -> Result<(), UpdateProjectError> {
    reject_unchanged_or_unacknowledged(&command)?;
    let mut tx = db.begin_write().await.context("starting project update")?;
    if let Some(name) = command.changes.mux_session_name.as_ref().into_option() {
        db.terminal_tabs()
            .close_for_project_rename(&command.project_id, name, &mut tx)
            .await?;
    }
    let updated = db
        .projects()
        .update(&command.project_id, &command.changes, &mut tx)
        .await
        .map_err(|error| match error {
            ProjectWriteError::Conflict => UpdateProjectError::Conflict,
            ProjectWriteError::TerminalLayoutNotFound => UpdateProjectError::TerminalLayoutNotFound,
            ProjectWriteError::Unexpected(error) => UpdateProjectError::Unexpected(error),
        })?;
    if !updated {
        return Err(UpdateProjectError::NotFound {
            project_id: command.project_id,
        });
    }
    tx.commit().await.context("committing project update")?;
    Ok(())
}

fn reject_unchanged_or_unacknowledged(command: &UpdateProject) -> Result<(), UpdateProjectError> {
    if command.changes.is_unchanged() {
        return Err(UpdateProjectError::NoChanges);
    }
    let warnings = command.unacknowledged_warnings();
    if warnings.is_empty() {
        Ok(())
    } else {
        Err(UpdateProjectError::WarningsUnacknowledged { warnings })
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        ProjectChanges, ProjectId, ProjectMuxSessionName, ProjectName, ProjectUpdateWarning,
        ProjectUpdateWarnings, SetField,
    };

    use super::{UpdateProject, UpdateProjectError, reject_unchanged_or_unacknowledged};

    fn rename_session(acknowledged_warnings: &[ProjectUpdateWarning]) -> UpdateProject {
        UpdateProject {
            project_id: ProjectId::try_new("MUX".to_owned()).unwrap(),
            changes: ProjectChanges {
                display_name: SetField::Set(ProjectName::try_new("Mimux".to_owned()).unwrap()),
                mux_session_name: SetField::Set(
                    ProjectMuxSessionName::try_new("renamed".to_owned()).unwrap(),
                ),
                ..ProjectChanges::default()
            },
            acknowledged_warnings: acknowledged_warnings.iter().copied().collect(),
        }
    }

    #[test]
    fn session_rename_requires_its_warning_to_be_acknowledged() {
        assert_eq!(
            rename_session(&[]).unacknowledged_warnings().as_slice(),
            [ProjectUpdateWarning::MuxSessionRenamed]
        );
        assert!(
            rename_session(&[ProjectUpdateWarning::MuxSessionRenamed])
                .unacknowledged_warnings()
                .is_empty()
        );
    }

    #[test]
    fn updates_without_selected_fields_are_rejected_before_any_write() {
        let command = UpdateProject {
            project_id: ProjectId::try_new("MUX".to_owned()).unwrap(),
            changes: ProjectChanges::default(),
            acknowledged_warnings: ProjectUpdateWarnings::default(),
        };

        assert!(matches!(
            reject_unchanged_or_unacknowledged(&command),
            Err(UpdateProjectError::NoChanges)
        ));
    }
}
