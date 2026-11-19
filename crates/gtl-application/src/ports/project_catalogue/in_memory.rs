//! A catalogue held in memory, for tests and the module's test harness.

use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
};

use futures_util::future::BoxFuture;
use gtl_models::projects::{
    catalogue::{Project, ProjectId, ProjectMutationOutcome, ProjectStatus},
    scope::ProjectScope,
};
use tokio::sync::watch;

use super::{
    NewCatalogueProject, ProjectCatalogue, ProjectCatalogueAccessError,
    RegisterCatalogueProjectError, SetCatalogueProjectStatusError,
};

#[derive(Default)]
struct Catalogue {
    projects: BTreeMap<ProjectId, Project>,
    default_scope: Option<ProjectScope>,
}

/// Projects and a default scope a test sets; registration refuses the same ID, title or directory
/// as core does.
pub struct InMemoryProjectCatalogue {
    catalogue: Mutex<Catalogue>,
    changes: watch::Sender<u64>,
}

impl Default for InMemoryProjectCatalogue {
    fn default() -> Self {
        Self {
            catalogue: Mutex::default(),
            changes: watch::Sender::new(0),
        }
    }
}

impl InMemoryProjectCatalogue {
    /// Adds or replaces `project`, as another module or core would.
    pub fn insert(&self, project: Project) {
        self.change(|catalogue| {
            catalogue.projects.insert(project.id.clone(), project);
        });
    }

    /// Removes the project `id`, as core's deletion would.
    pub fn remove(&self, id: &ProjectId) {
        self.change(|catalogue| {
            catalogue.projects.remove(id);
        });
    }

    /// Sets the box's default scope, as activating a profile would.
    pub fn set_default_scope(&self, scope: Option<ProjectScope>) {
        self.change(|catalogue| catalogue.default_scope = scope);
    }

    /// Every project the catalogue holds.
    #[must_use]
    pub fn projects(&self) -> Vec<Project> {
        self.read(|catalogue| catalogue.projects.values().cloned().collect())
    }

    fn read<T>(&self, read: impl FnOnce(&Catalogue) -> T) -> T {
        read(
            &self
                .catalogue
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }

    fn change<T>(&self, change: impl FnOnce(&mut Catalogue) -> T) -> T {
        let changed = change(
            &mut self
                .catalogue
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        self.changes.send_modify(|generation| *generation += 1);
        changed
    }
}

impl ProjectCatalogue for InMemoryProjectCatalogue {
    fn list_catalogue_projects(
        &self,
    ) -> BoxFuture<'_, Result<Vec<Project>, ProjectCatalogueAccessError>> {
        let projects = self.projects();
        Box::pin(async move { Ok(projects) })
    }

    fn get_catalogue_project<'a>(
        &'a self,
        id: &'a ProjectId,
    ) -> BoxFuture<'a, Result<Option<Project>, ProjectCatalogueAccessError>> {
        let project = self.read(|catalogue| catalogue.projects.get(id).cloned());
        Box::pin(async move { Ok(project) })
    }

    fn register_catalogue_project<'a>(
        &'a self,
        project: &'a NewCatalogueProject,
    ) -> BoxFuture<'a, Result<(), RegisterCatalogueProjectError>> {
        let taken = self.read(|catalogue| {
            catalogue.projects.values().any(|held| {
                held.id == project.id
                    || held.metadata.title.as_ref().to_lowercase()
                        == project.metadata.title.as_ref().to_lowercase()
                    || held.metadata.source == project.metadata.source
            })
        });
        let registered = if taken {
            Err(RegisterCatalogueProjectError::Conflict)
        } else {
            self.insert(Project {
                id: project.id.clone(),
                metadata: project.metadata.clone(),
                status: ProjectStatus::Active,
            });
            Ok(())
        };
        Box::pin(async move { registered })
    }

    fn set_catalogue_project_status<'a>(
        &'a self,
        id: &'a ProjectId,
        status: ProjectStatus,
    ) -> BoxFuture<'a, Result<ProjectMutationOutcome, SetCatalogueProjectStatusError>> {
        let held = self.read(|catalogue| catalogue.projects.get(id).map(|project| project.status));
        let outcome = match held {
            None => Err(SetCatalogueProjectStatusError::NotFound),
            Some(held) if held == status => Ok(ProjectMutationOutcome::Unchanged),
            Some(_) => {
                self.change(|catalogue| set_status(catalogue, id, status));
                Ok(ProjectMutationOutcome::Changed)
            }
        };
        Box::pin(async move { outcome })
    }

    fn get_catalogue_default_scope(
        &self,
    ) -> BoxFuture<'_, Result<Option<ProjectScope>, ProjectCatalogueAccessError>> {
        let scope = self.read(|catalogue| catalogue.default_scope.clone());
        Box::pin(async move { Ok(scope) })
    }

    fn subscribe_catalogue_changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }
}

fn set_status(catalogue: &mut Catalogue, id: &ProjectId, status: ProjectStatus) {
    if let Some(project) = catalogue.projects.get_mut(id) {
        project.status = status;
    }
}
