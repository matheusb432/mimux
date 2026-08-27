use anyhow::Context;
use mimux_models::{
    Project, ProjectAppearance, ProjectColor, ProjectIcon, ProjectId, ProjectMuxSessionName,
    ProjectName, ProjectPath, ProjectStatus,
};
use thiserror::Error;

use crate::ports::AppDbStore;

#[derive(Debug, Error)]
pub enum ProjectPersistenceError {
    #[error("project persistence failed")]
    Database(#[source] anyhow::Error),
    #[error("stored project data is invalid")]
    InvalidData(#[source] anyhow::Error),
}

struct PersistedProject {
    project_id: String,
    display_name: String,
    directory: String,
    mux_session_name: String,
    color: Option<String>,
    appearance_icon: String,
    appearance_color_override: Option<String>,
    disabled: bool,
}

pub(crate) async fn list_projects(
    database: &impl AppDbStore,
) -> Result<Vec<Project>, ProjectPersistenceError> {
    load_projects(database, false).await
}

pub(crate) async fn list_enabled_projects(
    database: &impl AppDbStore,
) -> Result<Vec<Project>, ProjectPersistenceError> {
    load_projects(database, true).await
}

async fn load_projects(
    database: &impl AppDbStore,
    enabled_only: bool,
) -> Result<Vec<Project>, ProjectPersistenceError> {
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
            disabled_at
        FROM project
        WHERE NOT ?1 OR disabled_at IS NULL
        ORDER BY project_id
        "#,
        enabled_only,
    )
    .fetch_all(database.pool())
    .await
    .map_err(|error| {
        ProjectPersistenceError::Database(
            anyhow::Error::new(error).context("listing persisted projects"),
        )
    })?;

    rows.into_iter()
        .map(|row| {
            decode_project(PersistedProject {
                project_id: row.project_id,
                display_name: row.display_name,
                directory: row.directory,
                mux_session_name: row.mux_session_name,
                color: row.color,
                appearance_icon: row.appearance_icon,
                appearance_color_override: row.appearance_color_override,
                disabled: row.disabled_at.is_some(),
            })
        })
        .collect()
}

pub(crate) async fn get_project(
    project_id: &ProjectId,
    database: &impl AppDbStore,
) -> Result<Option<Project>, ProjectPersistenceError> {
    load_project(project_id, database).await
}

async fn load_project(
    project_id: &ProjectId,
    database: &impl AppDbStore,
) -> Result<Option<Project>, ProjectPersistenceError> {
    let row = sqlx::query!(
        r#"
        SELECT
            project_id AS "project_id!",
            display_name AS "display_name!",
            directory AS "directory!",
            mux_session_name AS "mux_session_name!",
            color,
            appearance_icon AS "appearance_icon!",
            appearance_color_override,
            disabled_at
        FROM project
        WHERE project_id = ?1
        "#,
        project_id.as_ref(),
    )
    .fetch_optional(database.pool())
    .await
    .map_err(|error| {
        ProjectPersistenceError::Database(
            anyhow::Error::new(error).context("reading persisted project"),
        )
    })?;

    row.map(|row| {
        decode_project(PersistedProject {
            project_id: row.project_id,
            display_name: row.display_name,
            directory: row.directory,
            mux_session_name: row.mux_session_name,
            color: row.color,
            appearance_icon: row.appearance_icon,
            appearance_color_override: row.appearance_color_override,
            disabled: row.disabled_at.is_some(),
        })
    })
    .transpose()
}

fn decode_project(project: PersistedProject) -> Result<Project, ProjectPersistenceError> {
    let decode = || -> anyhow::Result<Project> {
        let configured_color = project
            .color
            .map(ProjectColor::try_new)
            .transpose()
            .context("validating stored project color")?;
        let color_override = project
            .appearance_color_override
            .map(ProjectColor::try_new)
            .transpose()
            .context("validating stored project color override")?;
        let icon = ProjectIcon::try_new(project.appearance_icon)
            .context("validating stored project appearance icon")?;
        let appearance_color = ProjectColor::resolve(color_override, configured_color);
        let appearance = if color_override.is_some() {
            ProjectAppearance::with_color_override(icon, appearance_color)
        } else {
            ProjectAppearance::with_inherited_color(icon, appearance_color)
        };

        Ok(Project::new_with_appearance(
            ProjectId::try_new(project.project_id).context("validating stored project ID")?,
            ProjectName::try_new(project.display_name)
                .context("validating stored project display name")?,
            ProjectMuxSessionName::try_new(project.mux_session_name)
                .context("validating stored project mux session name")?,
            ProjectPath::try_new(project.directory)
                .context("validating stored project directory")?,
            configured_color,
            appearance,
            if project.disabled {
                ProjectStatus::Disabled
            } else {
                ProjectStatus::Enabled
            },
        ))
    };

    decode().map_err(ProjectPersistenceError::InvalidData)
}
