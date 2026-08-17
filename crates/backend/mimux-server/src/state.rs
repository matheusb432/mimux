//! Composition root for the running server's dependencies and stream state.

use std::{path::PathBuf, sync::Arc};

use axum::extract::FromRef;
use mimux_application::ports::{ProjectClient, ProjectClientError};
use mimux_infra::{SqliteStore, fs::LocalFileSystem, pty::ChildSpec};
use mimux_models::Project;

use crate::http::endpoints::files::FileOperationAdmission;

pub type DynTerminal = Arc<dyn mimux_application::ports::TerminalClient>;

#[derive(Clone, Debug)]
pub enum ConfiguredProjectClient {
    Loom(mimux_infra::managed_project_client::ManagedProjectClient),
    None(mimux_infra::hermetic::NullProjectClient),
}

impl ProjectClient for ConfiguredProjectClient {
    async fn list_projects(&self) -> Result<Vec<Project>, ProjectClientError> {
        match self {
            Self::Loom(client) => client.list_projects().await,
            Self::None(client) => client.list_projects().await,
        }
    }
}

/// Holds dependencies shared by terminal WebSocket handlers.
#[derive(Clone)]
pub struct StreamState {
    pub(crate) spec: ChildSpec,
    pub(crate) cwd: PathBuf,
}

impl StreamState {
    #[must_use]
    pub fn new(spec: ChildSpec, cwd: PathBuf) -> Self {
        Self { spec, cwd }
    }
}

/// Dependencies composed for HTTP operations and terminal streams.
#[derive(Clone)]
pub struct AppState {
    pub(crate) file_system: LocalFileSystem,
    pub(crate) file_operations: FileOperationAdmission,
    pub(crate) database: SqliteStore,
    pub(crate) projects: ConfiguredProjectClient,
    pub(crate) terminal: DynTerminal,
    pub(crate) stream: StreamState,
}

impl AppState {
    #[must_use]
    pub fn new(
        database: SqliteStore,
        stream: StreamState,
        projects: ConfiguredProjectClient,
        terminal: DynTerminal,
    ) -> Self {
        Self {
            file_system: LocalFileSystem,
            file_operations: FileOperationAdmission::default(),
            database,
            projects,
            terminal,
            stream,
        }
    }
}

impl FromRef<AppState> for StreamState {
    fn from_ref(state: &AppState) -> Self {
        state.stream.clone()
    }
}
