//! The project list the git module reads: core's projects, which every module shares. The module
//! keeps only its settings for each project, keyed by project ID, and reaches titles, directories,
//! remotes, colors, groups, pause and the box's default scope through this port.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use gtl_models::{
    failure::{ErrorMeta, Failure, ProjectFailure, Resource},
    projects::{
        catalogue::{Project, ProjectId, ProjectMetadata, ProjectMutationOutcome, ProjectStatus},
        scope::ProjectScope,
    },
};
use tokio::sync::watch;

#[cfg(any(test, feature = "testing"))]
mod in_memory;

#[cfg(any(test, feature = "testing"))]
pub use in_memory::InMemoryProjectCatalogue;

/// Why the catalogue could not answer.
#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum ProjectCatalogueAccessError {
    #[error("project catalogue is temporarily unavailable")]
    #[meta(failure = ProjectFailure::CatalogueUnavailable)]
    Unavailable(#[source] anyhow::Error),
    #[error("project catalogue returned invalid data")]
    #[meta(private(DataLoss))]
    InvalidData(#[source] anyhow::Error),
}

/// Why the catalogue refused a new project.
#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum RegisterCatalogueProjectError {
    #[error("another project holds this project's ID, title, or directory")]
    #[meta(failure = ProjectFailure::AlreadyExists)]
    Conflict,
    #[error(transparent)]
    #[meta(transparent)]
    Access(#[from] ProjectCatalogueAccessError),
}

/// Why the catalogue did not change a project's status.
#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum SetCatalogueProjectStatusError {
    #[error("project was not found")]
    #[meta(failure = Failure::Gone { resource: Resource::Project })]
    NotFound,
    #[error(transparent)]
    #[meta(transparent)]
    Access(#[from] ProjectCatalogueAccessError),
}

/// A project the catalogue lacks, which joins it active.
#[derive(Clone, Debug)]
pub struct NewCatalogueProject {
    pub id: ProjectId,
    pub metadata: ProjectMetadata,
    pub include_in_full_export: bool,
}

/// The box's project list.
pub trait ProjectCatalogue: Send + Sync + 'static {
    /// Every project in the catalogue, in project-ID order.
    fn list_catalogue_projects(
        &self,
    ) -> BoxFuture<'_, Result<Vec<Project>, ProjectCatalogueAccessError>>;

    fn get_catalogue_project<'a>(
        &'a self,
        id: &'a ProjectId,
    ) -> BoxFuture<'a, Result<Option<Project>, ProjectCatalogueAccessError>>;

    /// Adds a project the catalogue lacks; another project holding its ID, title or directory
    /// refuses it.
    fn register_catalogue_project<'a>(
        &'a self,
        project: &'a NewCatalogueProject,
    ) -> BoxFuture<'a, Result<(), RegisterCatalogueProjectError>>;

    /// Pauses or resumes a project for every module, reporting whether it changed.
    fn set_catalogue_project_status<'a>(
        &'a self,
        id: &'a ProjectId,
        status: ProjectStatus,
    ) -> BoxFuture<'a, Result<ProjectMutationOutcome, SetCatalogueProjectStatusError>>;

    /// The box's default project scope: the active profile's shown projects, or `None` when no
    /// profile is active.
    fn get_catalogue_default_scope(
        &self,
    ) -> BoxFuture<'_, Result<Option<ProjectScope>, ProjectCatalogueAccessError>>;

    /// A counter that moves after each change to the catalogue or the default scope.
    fn subscribe_catalogue_changes(&self) -> watch::Receiver<u64>;
}

/// The catalogue a process root composes, shared by every adapter that reads it.
pub type SharedProjectCatalogue = Arc<dyn ProjectCatalogue>;
