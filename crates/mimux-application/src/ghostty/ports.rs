use std::path::Path;

use mimux_models::{
    HostSession, Profile, ProfileId, Project, ProjectId, RemoteHost, SessionName,
    TerminalShellLifecycle,
    ghostty::{ActivationToken, Appearance},
};
use mimux_wire::ghostty::{Action, SavedSettings, State};

/// Remote capabilities; implementations translate values and forward RPCs.
pub trait DesktopClient: Send + Sync + 'static {
    fn reconnect(&mut self) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn profiles(&self) -> impl Future<Output = anyhow::Result<Vec<Profile>>> + Send;
    fn projects(&self) -> impl Future<Output = anyhow::Result<Vec<Project>>> + Send;
    fn sessions(&self) -> impl Future<Output = anyhow::Result<Vec<SessionName>>> + Send;
    fn active_profile(&self) -> impl Future<Output = anyhow::Result<Option<ProfileId>>> + Send;
    fn terminal_lifecycle(
        &self,
    ) -> impl Future<Output = anyhow::Result<TerminalShellLifecycle>> + Send;
    fn create_session(
        &self,
        project: &ProjectId,
        session: &SessionName,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
    /// Creates a project's session on another host through the server, which asks that host's
    /// own Mimux to place it in the project's directory there.
    fn create_remote_session(
        &self,
        host: &RemoteHost,
        project: &ProjectId,
        session: &SessionName,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
    /// Ends a multiplexer session, on this machine or through its host's own Mimux, and closes
    /// its saved tabs on every client; succeeds when the session is already gone.
    fn delete_session(
        &self,
        session: &HostSession,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn open_tab(
        &self,
        profile: ProfileId,
        session: &HostSession,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn close_tab(
        &self,
        profile: ProfileId,
        session: &HostSession,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
}

pub struct NativeTab {
    pub id: u64,
    pub key: String,
    /// The title the tab shows, which can differ from the one requested while its bell rings.
    pub title: String,
}

pub struct NativeSessionTab {
    pub key: String,
    pub session: HostSession,
    pub title: String,
}

pub struct NativeTabUpdate {
    pub close: Vec<u64>,
    pub create: Vec<NativeSessionTab>,
    pub order: Vec<String>,
}

pub trait DesktopRenderer: Send + Sync + 'static {
    fn tabs(&self) -> impl Future<Output = anyhow::Result<Vec<NativeTab>>> + Send;
    fn update_tabs(
        &self,
        update: &NativeTabUpdate,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn create_picker_tab(&self) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn close_tab(&self, id: u64) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn focus_tab(&self, id: u64) -> impl Future<Output = anyhow::Result<()>> + Send;
    /// Raises the window without changing its selected tab.
    fn present(
        &self,
        activation_token: Option<&ActivationToken>,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn set_tab_title(
        &self,
        id: u64,
        title: &str,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn reload(&self) -> impl Future<Output = anyhow::Result<()>> + Send;
}

pub trait DesktopSettings: Send + Sync + 'static {
    fn load(&self) -> anyhow::Result<SavedSettings>;
    fn save(&self, settings: &SavedSettings) -> anyhow::Result<()>;
    fn write_config(&self, appearance: &Appearance) -> anyhow::Result<()>;
    fn shader_file_size(&self, path: &Path) -> anyhow::Result<Option<u64>>;
}

/// The companion's local request boundary, consumed by the settings picker.
pub trait DesktopController: Send + Sync + 'static {
    fn execute(&self, action: Action) -> impl Future<Output = anyhow::Result<State>> + Send;
}
