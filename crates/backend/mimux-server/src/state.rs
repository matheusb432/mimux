//! Composition root for the running server's dependencies and stream state.

use std::{path::PathBuf, sync::Arc};

use axum::extract::FromRef;
use mimux_infra::{SqliteStore, fs::LocalFileSystem, pty::ChildSpec};

use crate::http::endpoints::files::blocking::FileOperationAdmission;

pub type DynTerminal = Arc<dyn mimux_application::ports::TerminalClient>;
pub type DynProjects = Arc<dyn mimux_application::ports::ProjectClient>;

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
    pub(crate) projects: DynProjects,
    pub(crate) terminal: DynTerminal,
    pub(crate) stream: StreamState,
}

impl AppState {
    #[must_use]
    pub fn new(
        database: SqliteStore,
        stream: StreamState,
        projects: DynProjects,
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
