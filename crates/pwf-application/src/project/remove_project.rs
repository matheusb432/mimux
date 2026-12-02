use pwf_models::project::ProjectId;

use crate::ports::project_store::ProjectStore;

#[derive(Debug, thiserror::Error)]
pub enum RemoveProjectError {
    #[error("project not found: {id}")]
    ProjectNotFound { id: ProjectId },
    #[error("{context}: {source}")]
    Unexpected {
        context: &'static str,
        #[source]
        source: anyhow::Error,
    },
}

/// Removes a project from mimux's project list together with what pwf and gtl keep for it; its
/// task files, notes, and checkouts stay on disk.
#[cqrsy::command]
pub async fn execute(
    project_id: ProjectId,
    projects: &impl ProjectStore,
) -> Result<(), RemoveProjectError> {
    projects.remove_project(project_id).await
}
