use std::path::Path;

use mimux_models::ProfileFileFilter;

use super::list_directory::ProfileFileFilterRoot;
use crate::ports::{AppDbStore, FileSystem, ProjectClient, ProjectClientError};

pub(super) enum ResolvedProfileFileFilter {
    AllFiles,
    ProfileProjects { roots: Vec<ProfileFileFilterRoot> },
}

impl ResolvedProfileFileFilter {
    pub(super) fn into_profile_project_roots(self) -> Option<Vec<ProfileFileFilterRoot>> {
        match self {
            Self::AllFiles => None,
            Self::ProfileProjects { roots } => Some(roots),
        }
    }

    pub(super) fn root_for_path(&self, path: &Path) -> Option<ProfileFileFilterRoot> {
        let Self::ProfileProjects { roots } = self else {
            return None;
        };
        roots
            .iter()
            .filter(|root| path.starts_with(&root.path))
            .max_by_key(|root| root.path.components().count())
            .cloned()
    }
}

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    #[error("database failure: {message}")]
    Database { message: String },
    #[error("project source is unavailable: {message}")]
    ProjectSourceUnavailable { message: String },
}

pub(super) async fn resolve(
    database: &impl AppDbStore,
    projects: &impl ProjectClient,
    file_system: &dyn FileSystem,
) -> Result<ResolvedProfileFileFilter, Error> {
    let mut transaction = database
        .pool()
        .begin()
        .await
        .map_err(|error| Error::Database {
            message: error.to_string(),
        })?;
    let rows = sqlx::query!(
        r#"
        SELECT
            profile.file_filter AS "file_filter!",
            profile_project.project_id AS "project_id?"
        FROM profile_state
        JOIN profile
          ON profile.profile_id = profile_state.active_profile_id
        LEFT JOIN profile_project
          ON profile_project.profile_id = profile.profile_id
        WHERE profile_state.profile_state_id = 1
        ORDER BY profile_project.position
        "#,
    )
    .fetch_all(&mut *transaction)
    .await
    .map_err(|error| Error::Database {
        message: error.to_string(),
    })?;
    transaction
        .commit()
        .await
        .map_err(|error| Error::Database {
            message: format!("committing profile file filter read transaction: {error}"),
        })?;

    let Some(first) = rows.first() else {
        return Ok(ResolvedProfileFileFilter::AllFiles);
    };
    let file_filter = first
        .file_filter
        .parse::<ProfileFileFilter>()
        .map_err(|error| Error::Database {
            message: format!("validating stored profile file filter: {error}"),
        })?;
    if file_filter == ProfileFileFilter::AllFiles {
        return Ok(ResolvedProfileFileFilter::AllFiles);
    }

    let project_ids = rows
        .into_iter()
        .filter_map(|row| row.project_id)
        .collect::<Vec<_>>();
    if project_ids.is_empty() {
        return Ok(ResolvedProfileFileFilter::ProfileProjects { roots: Vec::new() });
    }
    let projects = projects
        .list_projects()
        .await
        .map_err(project_source_unavailable)?;
    let roots = project_ids
        .into_iter()
        .filter_map(|project_id| {
            let project = projects
                .iter()
                .find(|project| project.id().as_ref() == project_id)?;
            let opened = file_system.open(project.path().as_path()).ok()?;
            opened.metadata().is_dir.then(|| ProfileFileFilterRoot {
                project_name: project.title().clone(),
                path: opened.path().to_path_buf(),
                project_mux_session_name: project.mux_session_name().clone(),
            })
        })
        .collect();

    Ok(ResolvedProfileFileFilter::ProfileProjects { roots })
}

fn project_source_unavailable(error: ProjectClientError) -> Error {
    let message = match error {
        ProjectClientError::Unavailable { message, .. }
        | ProjectClientError::InvalidData { message, .. } => message,
    };
    Error::ProjectSourceUnavailable { message }
}
