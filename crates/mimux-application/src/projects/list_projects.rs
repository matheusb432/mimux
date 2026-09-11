use std::sync::Arc;

use anyhow::Context as _;
use mimux_models::{
    Project, ProjectAppearance, ProjectColor, ProjectIcon, ProjectId, ProjectMuxSessionName,
    ProjectName, ProjectPath, ProjectPushNotifications, ProjectStatus,
    project::upload_directory::{ProjectUploadDirectory, ProjectUploadDirectoryKind},
};
use thiserror::Error;

use super::{ProjectCatalogCache, decode_file_ignore_mode, decode_viewable_extensions};

#[derive(Debug)]
pub struct ListProjects;

#[derive(Debug, Error)]
pub enum ListProjectsError {
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Returns the complete project catalog in project-ID order.
#[cqrsy::query]
pub async fn execute(
    _query: ListProjects,
    connection: &mut sqlx::SqliteConnection,
    catalog: &ProjectCatalogCache,
) -> Result<Arc<[Project]>, ListProjectsError> {
    let mut cached = catalog.projects.lock().await;
    if let Some(projects) = cached.as_ref() {
        return Ok(Arc::clone(projects));
    }
    // Wait for any cancelled mutation's SQLite worker to finish its commit or rollback.
    let mut transaction = crate::database::begin_write(connection)
        .await
        .context("starting project catalog snapshot")?;
    let rows = sqlx::query!(
        r#"
        SELECT
            project_id AS "project_id!",
            display_name AS "display_name!",
            directory AS "directory!",
            mux_session_name AS "mux_session_name!",
            color,
            appearance_icon AS "appearance_icon!",
            appearance_color_override,
            viewable_extensions AS "viewable_extensions!",
            file_ignore_mode AS "file_ignore_mode!",
            upload_directory_kind AS "upload_directory_kind!",
            upload_directory AS "upload_directory!",
            push_notifications_enabled AS "push_notifications_enabled: bool",
            disabled_at IS NOT NULL AS "disabled!: bool"
        FROM project
        ORDER BY project_id
        "#,
    )
    .fetch_all(&mut *transaction)
    .await
    .context("listing persisted projects")?;

    let projects = rows
        .into_iter()
        .map(|row| {
            let configured_color = row
                .color
                .map(ProjectColor::try_new)
                .transpose()
                .context("validating stored project color")?;
            let color_override = row
                .appearance_color_override
                .map(ProjectColor::try_new)
                .transpose()
                .context("validating stored project color override")?;
            let icon = ProjectIcon::try_new(row.appearance_icon)
                .context("validating stored project appearance icon")?;
            let appearance_color = ProjectColor::resolve(color_override, configured_color);
            let appearance = if color_override.is_some() {
                ProjectAppearance::with_color_override(icon, appearance_color)
            } else {
                ProjectAppearance::with_inherited_color(icon, appearance_color)
            };
            let viewable_extensions = decode_viewable_extensions(&row.viewable_extensions)?;
            let file_ignore_mode = decode_file_ignore_mode(&row.file_ignore_mode)?;

            Ok::<Project, anyhow::Error>(
                Project::new_with_appearance(
                    ProjectId::try_new(row.project_id).context("validating stored project ID")?,
                    ProjectName::try_new(row.display_name)
                        .context("validating stored project display name")?,
                    ProjectMuxSessionName::try_new(row.mux_session_name)
                        .context("validating stored project mux session name")?,
                    ProjectPath::try_new(row.directory)
                        .context("validating stored project directory")?,
                    configured_color,
                    appearance,
                    if row.disabled {
                        ProjectStatus::Disabled
                    } else {
                        ProjectStatus::Enabled
                    },
                )
                .with_viewable_extensions(viewable_extensions)
                .with_file_ignore_mode(file_ignore_mode)
                .with_upload_directory(
                    ProjectUploadDirectory::try_new(
                        ProjectUploadDirectoryKind::try_from(row.upload_directory_kind.as_str())?,
                        row.upload_directory,
                    )
                    .context("validating stored project upload directory")?,
                )
                .with_push_notifications(ProjectPushNotifications::from(
                    row.push_notifications_enabled,
                )),
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    transaction
        .commit()
        .await
        .context("finishing project catalog snapshot")?;
    let projects: Arc<[Project]> = projects.into();
    *cached = Some(Arc::clone(&projects));
    Ok(projects)
}
