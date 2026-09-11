use anyhow::Context as _;
use mimux_models::{
    PatchField, ProjectChanges, ProjectFileIgnoreMode, ProjectId, ProjectUpdateWarnings,
    project::upload_directory::ProjectUploadDirectory,
};
use sqlx::error::ErrorKind;
use thiserror::Error;

use super::encode_viewable_extensions;
use crate::database;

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
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Replaces the selected project metadata fields without renaming or moving multiplexer sessions.
#[cqrsy::command]
pub async fn execute(
    command: UpdateProject,
    connection: &mut sqlx::SqliteConnection,
    catalog: &super::ProjectCatalogCache,
) -> Result<(), UpdateProjectError> {
    reject_unchanged_or_unacknowledged(&command)?;
    let _catalog = catalog.invalidate().await;
    let columns = ColumnUpdates::encode(&command.changes)?;

    let mut transaction = database::begin_write(connection)
        .await
        .context("starting project update transaction")?;
    if let Some(mux_session_name) = columns.mux_session_name {
        sqlx::query(
            "DELETE FROM profile_terminal_tab \
             WHERE project_id = ?1 \
               AND EXISTS (SELECT 1 FROM project \
                           WHERE project_id = ?1 AND mux_session_name <> ?2)",
        )
        .bind(command.project_id.as_ref())
        .bind(mux_session_name)
        .execute(&mut *transaction)
        .await
        .context("closing terminal tabs after project session rename")?;
    }
    let result = sqlx::query!(
        r#"
        UPDATE project
        SET
            display_name = CASE WHEN ?2 THEN ?3 ELSE display_name END,
            directory = CASE WHEN ?4 THEN ?5 ELSE directory END,
            mux_session_name = CASE WHEN ?6 THEN ?7 ELSE mux_session_name END,
            color = CASE WHEN ?8 THEN ?9 ELSE color END,
            viewable_extensions = CASE WHEN ?10 THEN ?11 ELSE viewable_extensions END,
            file_ignore_mode = CASE WHEN ?12 THEN ?13 ELSE file_ignore_mode END,
            upload_directory_kind = CASE WHEN ?14 THEN ?15 ELSE upload_directory_kind END,
            upload_directory = CASE WHEN ?14 THEN ?16 ELSE upload_directory END,
            push_notifications_enabled = CASE WHEN ?17 THEN ?18 ELSE push_notifications_enabled END
        WHERE project_id = ?1
        "#,
        command.project_id.as_ref(),
        columns.display_name.is_some(),
        columns.display_name,
        columns.directory.is_some(),
        columns.directory,
        columns.mux_session_name.is_some(),
        columns.mux_session_name,
        columns.update_color,
        columns.color,
        columns.viewable_extensions.is_some(),
        columns.viewable_extensions,
        columns.file_ignore_mode.is_some(),
        columns.file_ignore_mode,
        columns.upload_directory.is_some(),
        columns.upload_directory_kind,
        columns.upload_directory,
        columns.update_push_notifications,
        columns.push_notifications_enabled,
    )
    .execute(&mut *transaction)
    .await;

    match result {
        Ok(result) if result.rows_affected() == 0 => Err(UpdateProjectError::NotFound {
            project_id: command.project_id,
        }),
        Ok(_) => {
            transaction
                .commit()
                .await
                .context("committing project update transaction")?;
            Ok(())
        }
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

/// Column values for the selected fields; an absent value leaves its column untouched.
struct ColumnUpdates<'a> {
    display_name: Option<&'a str>,
    directory: Option<String>,
    mux_session_name: Option<&'a str>,
    update_color: bool,
    color: Option<String>,
    viewable_extensions: Option<String>,
    file_ignore_mode: Option<&'static str>,
    upload_directory_kind: Option<&'static str>,
    upload_directory: Option<&'a str>,
    update_push_notifications: bool,
    push_notifications_enabled: Option<bool>,
}

impl<'a> ColumnUpdates<'a> {
    fn encode(changes: &'a ProjectChanges) -> anyhow::Result<Self> {
        let (update_color, color) = match changes.color.as_ref() {
            PatchField::NoAction => (false, None),
            PatchField::Set(color) => (true, Some(color.to_string())),
            PatchField::Clear => (true, None),
        };
        let upload_directory = changes.upload_directory.as_ref().into_option();
        let push_notifications = changes
            .push_notifications
            .map(Option::<bool>::from)
            .into_option();
        Ok(Self {
            display_name: changes
                .display_name
                .as_ref()
                .map(AsRef::<str>::as_ref)
                .into_option(),
            directory: changes
                .directory
                .as_ref()
                .map(ToString::to_string)
                .into_option(),
            mux_session_name: changes
                .mux_session_name
                .as_ref()
                .map(AsRef::<str>::as_ref)
                .into_option(),
            update_color,
            color,
            viewable_extensions: changes
                .viewable_extensions
                .as_ref()
                .into_option()
                .map(encode_viewable_extensions)
                .transpose()
                .context("preparing project viewable file extensions")?,
            file_ignore_mode: changes
                .file_ignore_mode
                .map(ProjectFileIgnoreMode::as_str)
                .into_option(),
            upload_directory_kind: upload_directory.map(|directory| directory.kind().as_str()),
            upload_directory: upload_directory.map(ProjectUploadDirectory::as_str),
            update_push_notifications: push_notifications.is_some(),
            push_notifications_enabled: push_notifications.flatten(),
        })
    }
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
            project_id: ProjectId::try_new("MUX").unwrap(),
            changes: ProjectChanges {
                display_name: SetField::Set(ProjectName::try_new("Mimux").unwrap()),
                mux_session_name: SetField::Set(ProjectMuxSessionName::try_new("renamed").unwrap()),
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
            project_id: ProjectId::try_new("MUX").unwrap(),
            changes: ProjectChanges::default(),
            acknowledged_warnings: ProjectUpdateWarnings::default(),
        };

        assert!(matches!(
            reject_unchanged_or_unacknowledged(&command),
            Err(UpdateProjectError::NoChanges)
        ));
    }
}
