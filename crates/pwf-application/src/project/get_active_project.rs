use pwf_models::project::{InactiveProject, ProjectId};
use pwf_wire::project::{GetProject, ProjectStatusFilter};

use super::{
    Project,
    get_project::{self, GetProjectError},
};
use crate::ports::project_store::ProjectStore;

/// Reads one active managed project; a paused or unmanaged one answers
/// [`GetProjectError::ProjectNotActive`], naming its status, rather than not found.
#[cqrsy::query]
pub async fn execute(
    id: impl Into<ProjectId>,
    project_store: &impl ProjectStore,
) -> Result<Project, GetProjectError> {
    let id = id.into();
    let active = get_project::execute(
        GetProject::new(id.clone(), ProjectStatusFilter::ActiveOnly),
        project_store,
    )
    .await;
    let Err(GetProjectError::ProjectNotFound { .. }) = active else {
        return active;
    };
    let project = get_project::execute(
        GetProject::new(id, ProjectStatusFilter::IncludingPaused),
        project_store,
    )
    .await?;
    match InactiveProject::new(project.id.clone(), project.status) {
        Some(inactive) => Err(GetProjectError::ProjectNotActive(inactive)),
        None => Ok(project),
    }
}
