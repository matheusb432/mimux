//! Composition root for the running server's dependencies and stream state.

use std::{path::PathBuf, sync::Arc};

use axum::extract::FromRef;
use mimux_application::{
    ports::{AutostartManager, AutostartManagerError, MuxClient, MuxClientError},
    projects::ProjectCatalogCache,
    terminal::quick_read::TerminalQuickReadSessions,
};
use mimux_infra::{
    fs::{GitIgnoreFileVisibility, LocalFileSystem},
    pty::ChildSpec,
};
use mimux_models::{ProfileId, TerminalShellLifecycle};
use tokio::sync::broadcast;

use crate::file_operations::FileOperationAdmission;

pub type DynTerminal = Arc<dyn mimux_application::ports::TerminalClient>;

const PROFILE_TERMINAL_TAB_CHANGE_CAPACITY: usize = 64;

#[derive(Clone, Copy, Debug)]
pub(crate) enum ProfileTerminalTabChange {
    Profile(ProfileId),
    All,
}

#[derive(Clone)]
pub(crate) struct ProfileTerminalTabChanges {
    sender: broadcast::Sender<ProfileTerminalTabChange>,
}

impl Default for ProfileTerminalTabChanges {
    fn default() -> Self {
        let (sender, _) = broadcast::channel(PROFILE_TERMINAL_TAB_CHANGE_CAPACITY);
        Self { sender }
    }
}

impl ProfileTerminalTabChanges {
    pub(crate) fn notify_profile(&self, profile_id: ProfileId) {
        let _ = self
            .sender
            .send(ProfileTerminalTabChange::Profile(profile_id));
    }

    pub(crate) fn notify_all(&self) {
        let _ = self.sender.send(ProfileTerminalTabChange::All);
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<ProfileTerminalTabChange> {
        self.sender.subscribe()
    }
}

#[derive(Clone, Debug)]
pub enum ConfiguredMuxClient {
    Tmux(mimux_infra::tmux::TmuxMuxClient),
    None(mimux_infra::hermetic::NullMuxClient),
}

impl MuxClient for ConfiguredMuxClient {
    async fn session_names(&self) -> Result<Vec<mimux_models::SessionName>, MuxClientError> {
        match self {
            Self::Tmux(client) => client.session_names().await,
            Self::None(client) => client.session_names().await,
        }
    }

    async fn create_session(
        &self,
        session_name: &mimux_models::SessionName,
        directory: &mimux_models::ProjectPath,
    ) -> Result<(), MuxClientError> {
        match self {
            Self::Tmux(client) => client.create_session(session_name, directory).await,
            Self::None(client) => client.create_session(session_name, directory).await,
        }
    }
}

#[derive(Clone, Debug)]
pub enum ConfiguredAutostartManager {
    Native(mimux_infra::autostart::NativeAutostartManager),
    None(mimux_infra::hermetic::NullAutostartManager),
}

impl AutostartManager for ConfiguredAutostartManager {
    async fn set_enabled(&self, enabled: bool) -> Result<(), AutostartManagerError> {
        match self {
            Self::Native(manager) => manager.set_enabled(enabled).await,
            Self::None(manager) => manager.set_enabled(enabled).await,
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
    pub(crate) terminal_activity: Option<crate::terminal_activity::TerminalActivityMonitor>,
    pub(crate) file_system: LocalFileSystem,
    pub(crate) project_file_visibility: GitIgnoreFileVisibility<LocalFileSystem>,
    pub(crate) file_operations: FileOperationAdmission,
    pub(crate) database: sqlx::SqlitePool,
    pub(crate) project_catalog: Arc<ProjectCatalogCache>,
    pub(crate) autostart: ConfiguredAutostartManager,
    pub(crate) push: mimux_infra::web_push::WebPushGateway,
    pub(crate) profile_terminal_tab_changes: ProfileTerminalTabChanges,
    pub(crate) recent_file_sessions: TerminalQuickReadSessions,
    pub(crate) mux: ConfiguredMuxClient,
    pub(crate) terminal: DynTerminal,
    pub(crate) active_terminal_shell_lifecycle: TerminalShellLifecycle,
    pub(crate) stream: StreamState,
}

impl AppState {
    #[must_use]
    pub fn new(
        database: sqlx::SqlitePool,
        autostart: ConfiguredAutostartManager,
        push: mimux_infra::web_push::WebPushGateway,
        stream: StreamState,
        mux: ConfiguredMuxClient,
        terminal: DynTerminal,
        active_terminal_shell_lifecycle: TerminalShellLifecycle,
    ) -> Self {
        let file_system = LocalFileSystem;
        Self {
            terminal_activity: (cfg!(any(target_os = "linux", target_os = "macos"))
                && active_terminal_shell_lifecycle == TerminalShellLifecycle::Tmux
                && matches!(mux, ConfiguredMuxClient::Tmux(_)))
            .then(crate::terminal_activity::TerminalActivityMonitor::new),
            project_file_visibility: GitIgnoreFileVisibility::new(file_system),
            file_system,
            file_operations: FileOperationAdmission::default(),
            database,
            project_catalog: Arc::new(ProjectCatalogCache::default()),
            autostart,
            push,
            profile_terminal_tab_changes: ProfileTerminalTabChanges::default(),
            recent_file_sessions: TerminalQuickReadSessions::default(),
            mux,
            terminal,
            active_terminal_shell_lifecycle,
            stream,
        }
    }
}

impl FromRef<AppState> for StreamState {
    fn from_ref(state: &AppState) -> Self {
        state.stream.clone()
    }
}
