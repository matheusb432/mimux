//! Composition root for the running server's dependencies and stream state.

use std::{path::PathBuf, sync::Arc};

use axum::extract::FromRef;
use mimux_application::{
    ports::{AutostartManager, AutostartManagerError},
    terminal::quick_read::TerminalQuickReadSessions,
};
use mimux_infra::{
    fs::{GitIgnoreFileVisibility, LocalFileSystem},
    pty::ChildSpec,
    tmux::Tmux,
};
use mimux_models::{ProfileId, RemoteHost, TerminalShellLifecycle};
use tokio::sync::broadcast;

use crate::{
    agents::AgentMonitor, claude_usage::ClaudeUsageMonitor,
    file_operations::FileOperationAdmission, remote_hosts::RemoteHosts,
};

pub type DynTerminal = Arc<dyn mimux_application::ports::TerminalClient>;

const COMMITTED_CHANGES_CAPACITY: usize = 64;

/// Names the stored state that a committed write changed.
///
/// Live views reload when a change touches the state they derive from: profile terminal tab
/// watchers follow their profile's membership, the project catalog, and shared project tabs;
/// attention pushes follow the project catalog and push subscriptions; catalog watchers follow
/// profiles, projects, and terminal configuration.
#[derive(Clone, Copy, Debug)]
pub(crate) enum CommittedChange {
    /// One profile's project membership, or its deletion.
    ProfileMembership(ProfileId),
    /// Profile creation, appearance, layout or file-filter selection, or the shared active
    /// profile; none of these change saved tabs.
    ProfileSettings,
    /// Any project mutation.
    ProjectCatalog,
    /// Saved terminal tabs, shared by every profile containing their project.
    ProjectTerminalTabs,
    PushSubscriptions,
    SystemSettings,
    /// Terminal actions, layouts, keybars, command menus, or controls.
    TerminalConfiguration,
}

#[derive(Clone)]
pub(crate) struct CommittedChanges {
    sender: broadcast::Sender<CommittedChange>,
}

impl Default for CommittedChanges {
    fn default() -> Self {
        let (sender, _) = broadcast::channel(COMMITTED_CHANGES_CAPACITY);
        Self { sender }
    }
}

impl CommittedChanges {
    pub(crate) fn publish(&self, change: CommittedChange) {
        let _ = self.sender.send(change);
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<CommittedChange> {
        self.sender.subscribe()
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

/// Holds dependencies shared by terminal WebTransport handlers.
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
    pub(crate) db: mimux_infra::app_db::SqliteAppDb,
    pub(crate) autostart: ConfiguredAutostartManager,
    pub(crate) push: mimux_infra::web_push::WebPushGateway,
    pub(crate) committed_changes: CommittedChanges,
    pub(crate) recent_file_sessions: TerminalQuickReadSessions,
    /// Inspects tmux panes for activity; present only for the tmux lifecycle.
    pub(crate) terminal_activity_client: Option<Tmux>,
    pub(crate) terminal: DynTerminal,
    pub(crate) active_terminal_shell_lifecycle: TerminalShellLifecycle,
    pub(crate) stream: StreamState,
    pub(crate) remote_hosts: RemoteHosts,
    pub(crate) agents: AgentMonitor,
    pub(crate) claude_usage: ClaudeUsageMonitor,
}

impl AppState {
    #[must_use]
    pub fn new(
        database: sqlx::SqlitePool,
        autostart: ConfiguredAutostartManager,
        push: mimux_infra::web_push::WebPushGateway,
        stream: StreamState,
        terminal_activity_client: Option<Tmux>,
        terminal: DynTerminal,
        active_terminal_shell_lifecycle: TerminalShellLifecycle,
    ) -> Self {
        let file_system = LocalFileSystem;
        Self {
            terminal_activity: (cfg!(any(target_os = "linux", target_os = "macos"))
                && terminal_activity_client.is_some())
            .then(crate::terminal_activity::TerminalActivityMonitor::new),
            project_file_visibility: GitIgnoreFileVisibility::new(file_system),
            file_system,
            file_operations: FileOperationAdmission::default(),
            db: mimux_infra::app_db::SqliteAppDb::new(database.clone()),
            database,
            autostart,
            push,
            committed_changes: CommittedChanges::default(),
            recent_file_sessions: TerminalQuickReadSessions::default(),
            terminal_activity_client,
            terminal,
            active_terminal_shell_lifecycle,
            stream,
            remote_hosts: RemoteHosts::new(Vec::new(), mimux_infra::ssh::SshRemoteHosts::default()),
            agents: AgentMonitor::new(
                None,
                Vec::new(),
                mimux_infra::ssh::SshRemoteHosts::default(),
                mimux_infra::pwf::PwfTasks::default(),
                None,
            ),
            claude_usage: ClaudeUsageMonitor::new(Vec::new(), None, None),
        }
    }

    /// Lists and attaches the sessions of the configured SSH hosts through `client`.
    #[must_use]
    pub fn with_remote_hosts(
        mut self,
        hosts: Vec<RemoteHost>,
        client: mimux_infra::ssh::SshRemoteHosts,
    ) -> Self {
        self.remote_hosts = RemoteHosts::new(hosts, client);
        self
    }

    /// Follows the agents in `tmux`'s panes and the configured hosts' agents, raising attention
    /// through the terminal activity monitor. Call after [`Self::with_remote_hosts`].
    #[must_use]
    pub fn with_agents(mut self, tmux: Option<Tmux>, pwf: mimux_infra::pwf::PwfTasks) -> Self {
        self.agents = AgentMonitor::new(
            tmux,
            self.remote_hosts.configured().to_vec(),
            self.remote_hosts.client.clone(),
            pwf,
            self.terminal_activity
                .as_ref()
                .map(crate::terminal_activity::TerminalActivityMonitor::agent_attention),
        );
        self
    }

    /// Follows the usage of `accounts` through `client`, and of the homes status lines report,
    /// with `default_home` for a session that names none.
    #[must_use]
    pub(crate) fn with_claude_usage(
        mut self,
        accounts: Vec<mimux_models::claude_usage::ClaudeAccount>,
        client: Option<crate::claude_usage::ConfiguredClaudeUsageClient>,
        default_home: Option<mimux_models::agents::ClaudeHome>,
    ) -> Self {
        self.claude_usage = ClaudeUsageMonitor::new(accounts, client, default_home);
        self
    }
}

impl FromRef<AppState> for StreamState {
    fn from_ref(state: &AppState) -> Self {
        state.stream.clone()
    }
}
