//! The box's one project list, which mimux's core owns: each project's title, directory, status,
//! and creation time, and the active profile's projects. pwf keeps only its own settings for the
//! projects it tracks and reads the rest here.

use std::{
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
};

use pwf_models::project::{ProjectCreatedAt, ProjectId, ProjectName, ProjectStatus};
use pwf_wire::project::ProjectScopeDefault;
use tokio::sync::watch;

/// What a catalogue operation returns, boxed so the store can hold any catalogue.
pub type CatalogueFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// An absolute project directory.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CatalogueProjectDirectory(PathBuf);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("project directory {} is not absolute", path.display())]
pub struct CatalogueProjectDirectoryError {
    pub path: PathBuf,
}

impl CatalogueProjectDirectory {
    /// # Errors
    ///
    /// Fails when `path` is not absolute.
    pub fn try_new(path: PathBuf) -> Result<Self, CatalogueProjectDirectoryError> {
        if path.is_absolute() {
            Ok(Self(path))
        } else {
            Err(CatalogueProjectDirectoryError { path })
        }
    }

    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }

    #[must_use]
    pub fn into_path(self) -> PathBuf {
        self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogueProject {
    pub id: ProjectId,
    pub title: ProjectName,
    pub directory: CatalogueProjectDirectory,
    pub status: ProjectStatus,
    pub created_at: ProjectCreatedAt,
}

/// A project to add to the catalogue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogueProjectRegistration {
    pub id: ProjectId,
    pub title: ProjectName,
    pub directory: CatalogueProjectDirectory,
}

/// The field another catalogue project already holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogueConflict {
    Id,
    Title,
    Directory,
}

impl std::fmt::Display for CatalogueConflict {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Id => "ID",
            Self::Title => "title",
            Self::Directory => "directory",
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ProjectCatalogueError {
    #[error("project {id} is not in mimux's project list")]
    ProjectNotFound { id: ProjectId },
    #[error("another project in mimux's project list has this {field}")]
    Conflict { field: CatalogueConflict },
    #[error("cannot reach mimux's project list: {0:#}")]
    Unexpected(#[source] anyhow::Error),
}

pub trait ProjectCatalogue: Send + Sync + 'static {
    fn projects_list(
        &self,
    ) -> CatalogueFuture<'_, Result<Vec<CatalogueProject>, ProjectCatalogueError>>;

    fn project_get<'a>(
        &'a self,
        id: &'a ProjectId,
    ) -> CatalogueFuture<'a, Result<Option<CatalogueProject>, ProjectCatalogueError>>;

    /// Adds a project; the catalogue picks whatever else it needs, such as a session name.
    fn project_register(
        &self,
        registration: CatalogueProjectRegistration,
    ) -> CatalogueFuture<'_, Result<CatalogueProject, ProjectCatalogueError>>;

    /// Pauses a project, leaving a paused one as it is.
    fn project_pause<'a>(
        &'a self,
        id: &'a ProjectId,
    ) -> CatalogueFuture<'a, Result<CatalogueProject, ProjectCatalogueError>>;

    /// Resumes a project, leaving an active one as it is.
    fn project_resume<'a>(
        &'a self,
        id: &'a ProjectId,
    ) -> CatalogueFuture<'a, Result<CatalogueProject, ProjectCatalogueError>>;

    /// Removes a project from the catalogue together with the tasks and git modules' settings for
    /// it in one write, and leaves files on disk as they are. Fails with `ProjectNotFound` when
    /// neither the catalogue nor either module's settings hold the project.
    fn project_remove<'a>(
        &'a self,
        id: &'a ProjectId,
    ) -> CatalogueFuture<'a, Result<(), ProjectCatalogueError>>;

    fn project_title_set<'a>(
        &'a self,
        id: &'a ProjectId,
        title: ProjectName,
    ) -> CatalogueFuture<'a, Result<CatalogueProject, ProjectCatalogueError>>;

    fn project_directory_set<'a>(
        &'a self,
        id: &'a ProjectId,
        directory: CatalogueProjectDirectory,
    ) -> CatalogueFuture<'a, Result<CatalogueProject, ProjectCatalogueError>>;

    /// The active profile's projects, or `None` while no profile is active.
    fn scope_default_get(
        &self,
    ) -> CatalogueFuture<'_, Result<Option<ProjectScopeDefault>, ProjectCatalogueError>>;

    /// Advances after each committed change to the catalogue's projects or profiles.
    fn changes_subscribe(&self) -> watch::Receiver<u64>;
}
