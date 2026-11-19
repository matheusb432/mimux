use std::sync::Arc;

use mimux_models::{
    NewProject, Project, ProjectAffiliation, ProjectChanges, ProjectId, ProjectStatus,
};
use thiserror::Error;

use crate::projects::set_project_appearance::SetProjectAppearance;

#[derive(Debug, Error)]
pub enum ProjectWriteError {
    #[error("project identity or metadata already exists")]
    Conflict,
    #[error("selected terminal layout was not found")]
    TerminalLayoutNotFound,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[allow(async_fn_in_trait)]
pub trait ProjectReadStore<Database>: Send + Sync {
    async fn list(&self, database: &Database) -> anyhow::Result<Arc<[Project]>>;
    async fn get(&self, id: &ProjectId, database: &Database) -> anyhow::Result<Option<Project>>;
}

/// Methods execute within the supplied transaction and never control its lifecycle.
#[allow(async_fn_in_trait)]
pub trait ProjectWriteStore<T>: Send + Sync {
    async fn status(&self, id: &ProjectId, tx: &mut T) -> anyhow::Result<Option<ProjectStatus>>;
    /// Each managed project with the affiliation and its status, in ID order.
    async fn managed_statuses_by_affiliation(
        &self,
        affiliation: ProjectAffiliation,
        tx: &mut T,
    ) -> anyhow::Result<Vec<(ProjectId, ProjectStatus)>>;
    async fn insert(&self, project: &NewProject, tx: &mut T) -> Result<(), ProjectWriteError>;
    async fn update(
        &self,
        id: &ProjectId,
        changes: &ProjectChanges,
        tx: &mut T,
    ) -> Result<bool, ProjectWriteError>;
    async fn set_appearance(
        &self,
        appearance: &SetProjectAppearance,
        tx: &mut T,
    ) -> anyhow::Result<bool>;
    /// Stores the project's pause and management, stamping when each began.
    async fn set_status(
        &self,
        id: &ProjectId,
        status: ProjectStatus,
        tx: &mut T,
    ) -> anyhow::Result<()>;
    async fn delete(&self, id: &ProjectId, tx: &mut T) -> anyhow::Result<bool>;
}
