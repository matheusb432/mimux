use std::future::Future;

use gtl_models::{
    failure::ErrorMeta,
    git::RemoteUrlError,
    paths::{ProjectNameError, RepositoryRootError},
    projects::{ProjectRepository, scope::ProjectScope},
};

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum ProjectClientError {
    #[error(transparent)]
    #[meta(private(Unavailable))]
    Unavailable(#[from] ProjectCatalogueUnavailableError),
    #[error(transparent)]
    #[meta(private(DataLoss))]
    InvalidData(#[from] ProjectCatalogueDataError),
}

#[derive(Debug, thiserror::Error)]
pub enum ProjectCatalogueUnavailableError {
    #[error("project catalogue is temporarily unavailable")]
    Dependency(#[source] anyhow::Error),
}

#[derive(Debug, thiserror::Error)]
pub enum ProjectCatalogueDataError {
    #[error("project catalogue returned invalid data")]
    Dependency(#[source] anyhow::Error),
    #[error("project catalogue returned an invalid project name")]
    ProjectName(#[from] ProjectNameError),
    #[error("project catalogue returned an invalid Git remote")]
    GitRemote(#[from] RemoteUrlError),
    #[error("project catalogue returned an invalid repository root")]
    RepositoryRoot(#[from] RepositoryRootError),
}

pub trait ProjectClient: Clone + Send + Sync + 'static {
    /// Lists active projects, only those in `scope` when one is given.
    fn list_projects(
        &self,
        scope: Option<&ProjectScope>,
    ) -> impl Future<Output = Result<Vec<ProjectRepository>, ProjectClientError>> + Send;
}
