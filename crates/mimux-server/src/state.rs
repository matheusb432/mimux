//! Composition root for the running server's dependencies and stream state.

use std::{path::PathBuf, sync::Arc};

use axum::extract::FromRef;
use mimux_application::ports::{ProjectMuxClient, ProjectMuxClientError};
use mimux_infra::{SqliteStore, fs::LocalFileSystem, pty::ChildSpec};

use crate::file_operations::FileOperationAdmission;

pub type DynTerminal = Arc<dyn mimux_application::ports::TerminalClient>;

#[derive(Clone, Debug)]
pub enum ConfiguredProjectMuxClient {
    Tmux(mimux_infra::tmux::TmuxProjectClient),
    None(mimux_infra::hermetic::NullProjectMuxClient),
}

impl ProjectMuxClient for ConfiguredProjectMuxClient {
    async fn session_names(&self) -> Result<Vec<mimux_models::SessionName>, ProjectMuxClientError> {
        match self {
            Self::Tmux(client) => client.session_names().await,
            Self::None(client) => client.session_names().await,
        }
    }

    async fn create_session(
        &self,
        session_name: &mimux_models::SessionName,
        directory: &mimux_models::ProjectPath,
    ) -> Result<(), ProjectMuxClientError> {
        match self {
            Self::Tmux(client) => client.create_session(session_name, directory).await,
            Self::None(client) => client.create_session(session_name, directory).await,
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

/// Dependencies composed for gRPC operations and terminal streams.
#[derive(Clone)]
pub struct AppState {
    pub(crate) file_system: LocalFileSystem,
    pub(crate) file_operations: FileOperationAdmission,
    pub(crate) database: SqliteStore,
    pub(crate) project_mux: ConfiguredProjectMuxClient,
    pub(crate) terminal: DynTerminal,
    pub(crate) stream: StreamState,
}

impl AppState {
    #[must_use]
    pub fn new(
        database: SqliteStore,
        stream: StreamState,
        project_mux: ConfiguredProjectMuxClient,
        terminal: DynTerminal,
    ) -> Self {
        Self {
            file_system: LocalFileSystem,
            file_operations: FileOperationAdmission::default(),
            database,
            project_mux,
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
