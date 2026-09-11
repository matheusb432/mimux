pub mod create_project;
pub mod create_project_terminal_sessions;
pub mod delete_project;
pub mod disable_project;
pub mod enable_project;
pub mod get_project;
pub mod list_projects;
pub mod set_project_appearance;
pub mod update_project;

use std::sync::Arc;

use anyhow::Context as _;
use mimux_models::{Project, ProjectFileIgnoreMode, ViewableFileExtension, ViewableFileExtensions};
use tokio::sync::{Mutex, MutexGuard};

/// One full, sorted catalog for one database and server lifetime.
/// Share this instance across all project operations. Mutations invalidate it before writing;
/// direct SQLite edits require a server restart. Failed loads are never retained.
#[derive(Default)]
pub struct ProjectCatalogCache {
    projects: Mutex<Option<Arc<[Project]>>>,
}

impl ProjectCatalogCache {
    async fn invalidate(&self) -> MutexGuard<'_, Option<Arc<[Project]>>> {
        let mut projects = self.projects.lock().await;
        *projects = None;
        projects
    }
}

pub(crate) fn encode_viewable_extensions(
    extensions: &ViewableFileExtensions,
) -> anyhow::Result<String> {
    let values = extensions
        .as_slice()
        .iter()
        .map(ViewableFileExtension::as_str)
        .collect::<Vec<_>>();
    serde_json::to_string(&values).context("encoding viewable file extensions")
}

pub(crate) fn decode_viewable_extensions(raw: &str) -> anyhow::Result<ViewableFileExtensions> {
    let values = serde_json::from_str::<Vec<String>>(raw)
        .context("decoding stored viewable file extensions")?;
    ViewableFileExtensions::try_new(values).context("validating stored viewable file extensions")
}

pub(crate) fn decode_file_ignore_mode(raw: &str) -> anyhow::Result<ProjectFileIgnoreMode> {
    ProjectFileIgnoreMode::try_from(raw).context("validating stored project file ignore mode")
}
