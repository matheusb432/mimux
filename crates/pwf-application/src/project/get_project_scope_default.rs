use pwf_wire::project::ProjectScopeDefault;

use crate::ports::project_catalogue::{ProjectCatalogue, ProjectCatalogueError};

/// The box's active mimux profile's projects, or `None` while no profile is active.
#[cqrsy::query]
pub async fn execute(
    catalogue: &dyn ProjectCatalogue,
) -> Result<Option<ProjectScopeDefault>, ProjectCatalogueError> {
    catalogue.scope_default_get().await
}
