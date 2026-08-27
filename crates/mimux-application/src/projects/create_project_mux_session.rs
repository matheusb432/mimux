use mimux_models::{ProjectId, ProjectMuxSessions, SessionName};
use thiserror::Error;

use super::persistence::{self, ProjectPersistenceError};
use crate::ports::{AppDbStore, ProjectMuxClient, ProjectMuxClientError};

pub struct CreateProjectMuxSession {
    pub project_id: ProjectId,
    pub session_name: SessionName,
}

#[derive(Debug, Error)]
pub enum CreateProjectMuxSessionError {
    #[error("project not found: {project_id}")]
    ProjectNotFound { project_id: ProjectId },
    #[error("multiplexer session does not belong to project: {project_id}/{session_name}")]
    InvalidSessionSelection {
        project_id: ProjectId,
        session_name: SessionName,
    },
    #[error("multiplexer session already exists: {session_name}")]
    AlreadyExists { session_name: SessionName },
    #[error(transparent)]
    Persistence(#[from] ProjectPersistenceError),
    #[error("creating project multiplexer session")]
    Creation(#[source] ProjectMuxClientError),
}

/// Creates one canonical or derived multiplexer session for an enabled project.
#[cqrsy::command]
pub async fn execute(
    command: CreateProjectMuxSession,
    database: &impl AppDbStore,
    multiplexer: &impl ProjectMuxClient,
) -> Result<(), CreateProjectMuxSessionError> {
    let projects = persistence::list_enabled_projects(database).await?;
    let project = projects
        .iter()
        .find(|project| project.id() == &command.project_id)
        .ok_or_else(|| CreateProjectMuxSessionError::ProjectNotFound {
            project_id: command.project_id.clone(),
        })?;
    let supported = ProjectMuxSessions::supported_session_names(project.mux_session_name());
    let collides_with_another_project = projects.iter().any(|candidate| {
        candidate.id() != project.id()
            && SessionName::from(candidate.mux_session_name().clone()) == command.session_name
    });
    if !supported.contains(&command.session_name) || collides_with_another_project {
        return Err(CreateProjectMuxSessionError::InvalidSessionSelection {
            project_id: command.project_id,
            session_name: command.session_name,
        });
    }

    match multiplexer
        .create_session(&command.session_name, project.path())
        .await
    {
        Ok(()) => Ok(()),
        Err(ProjectMuxClientError::AlreadyExists { session_name }) => {
            Err(CreateProjectMuxSessionError::AlreadyExists { session_name })
        }
        Err(error) => Err(CreateProjectMuxSessionError::Creation(error)),
    }
}
