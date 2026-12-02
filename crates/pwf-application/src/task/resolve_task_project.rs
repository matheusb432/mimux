use pwf_models::{
    project::{InactiveProject, Project, ProjectId},
    task::TaskId,
};

use crate::{
    ports::project_store::ProjectStore,
    project::{get_active_project, get_project::GetProjectError},
};

#[derive(Debug, thiserror::Error)]
pub enum ResolveTaskProjectError {
    #[error("Unknown project ID `{project_id}` for task {task_id}")]
    UnknownProjectId {
        task_id: TaskId,
        project_id: ProjectId,
    },
    #[error("{task_id}: {project}")]
    ProjectNotActive {
        task_id: TaskId,
        project: InactiveProject,
    },
    #[error(transparent)]
    QueryProject(anyhow::Error),
}

#[cqrsy::query]
pub async fn execute(
    id: TaskId,
    project_store: &impl ProjectStore,
) -> Result<Project, ResolveTaskProjectError> {
    let project = get_active_project::execute(id.project_id().clone(), project_store)
        .await
        .map_err(|error| match error {
            GetProjectError::ProjectNotFound { id: project_id } => {
                ResolveTaskProjectError::UnknownProjectId {
                    task_id: id.clone(),
                    project_id,
                }
            }
            GetProjectError::ProjectNotActive(project) => {
                ResolveTaskProjectError::ProjectNotActive {
                    task_id: id.clone(),
                    project,
                }
            }
            error @ GetProjectError::Unexpected { .. } => {
                ResolveTaskProjectError::QueryProject(anyhow::Error::new(error))
            }
        })?;

    Ok(project)
}
