use gtl_models::{failure::ErrorMeta, projects::scope::ProjectScope};

use crate::ports::ProjectScopeStore;

/// Replaces the default project scope; `None` clears it so defaults cover every project.
#[derive(Debug, Clone)]
pub struct UpdateProjectScope {
    pub scope: Option<ProjectScope>,
}

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum UpdateProjectScopeError {
    #[error("could not store the default project scope")]
    #[meta(private(Internal))]
    Store(#[source] anyhow::Error),
}

#[cqrsy::command]
pub fn execute(
    request: &UpdateProjectScope,
    store: &impl ProjectScopeStore,
) -> Result<(), UpdateProjectScopeError> {
    store
        .replace(request.scope.as_ref())
        .map_err(UpdateProjectScopeError::Store)
}
