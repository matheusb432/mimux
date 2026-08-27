use std::path::Path;

use mimux_models::ProfileFileFilter;

use super::list_directory::ProfileFileFilterRoot;
use crate::ports::{AppDbStore, FileSystem};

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
}

pub(super) async fn resolve(
    database: &impl AppDbStore,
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
            project.display_name AS "display_name?",
            project.directory AS "directory?",
            project.mux_session_name AS "mux_session_name?"
        FROM profile_state
        JOIN profile
          ON profile.profile_id = profile_state.active_profile_id
        LEFT JOIN profile_project
          ON profile_project.profile_id = profile.profile_id
         AND profile_project.position IS NOT NULL
        LEFT JOIN project
          ON project.project_id = profile_project.project_id
         AND project.disabled_at IS NULL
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

    let mut roots = Vec::new();
    for row in rows {
        let (Some(display_name), Some(directory), Some(mux_session_name)) =
            (row.display_name, row.directory, row.mux_session_name)
        else {
            continue;
        };
        let project_name =
            mimux_models::ProjectName::try_new(display_name).map_err(|error| Error::Database {
                message: format!("validating stored project display name: {error}"),
            })?;
        let project_mux_session_name =
            mimux_models::ProjectMuxSessionName::try_new(mux_session_name).map_err(|error| {
                Error::Database {
                    message: format!("validating stored project mux session name: {error}"),
                }
            })?;
        let Ok(opened) = file_system.open(Path::new(&directory)) else {
            continue;
        };
        if opened.metadata().is_dir {
            roots.push(ProfileFileFilterRoot {
                project_name,
                path: opened.path().to_path_buf(),
                project_mux_session_name,
            });
        }
    }

    Ok(ResolvedProfileFileFilter::ProfileProjects { roots })
}
