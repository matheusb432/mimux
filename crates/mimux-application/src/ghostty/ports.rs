use std::path::Path;

use mimux_models::{
    HostSession, Profile, ProfileId, Project, ProjectAppearance, ProjectId, ProjectName,
    RemoteHost, RemoteHostWakeRefusal, SessionName, TerminalShellLifecycle, ghostty::Appearance,
    terminal_catalog::TerminalCatalog,
};
use mimux_wire::ghostty::SavedSettings;

/// Remote capabilities; implementations translate values and forward RPCs.
pub trait DesktopClient: Send + Sync + 'static {
    fn reconnect(&mut self) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn refresh_remote_hosts(&self) -> impl Future<Output = anyhow::Result<()>> + Send;
    /// Asks the server to send `host`'s Wake-on-LAN packet on the host's home network.
    fn wake_remote_host(
        &self,
        host: &RemoteHost,
    ) -> impl Future<Output = Result<(), DesktopWakeError>> + Send;
    fn ensure_session(
        &self,
        session: &HostSession,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn profiles(&self) -> impl Future<Output = anyhow::Result<Vec<Profile>>> + Send;
    /// Every project, paused ones included, which a catalog leaves out unless its profile holds
    /// them.
    fn projects(&self) -> impl Future<Output = anyhow::Result<Vec<Project>>> + Send;
    /// The sessions this machine runs.
    fn local_sessions(&self) -> impl Future<Output = anyhow::Result<Vec<SessionName>>> + Send;
    fn catalog(
        &self,
        profile_id: ProfileId,
    ) -> impl Future<Output = anyhow::Result<TerminalCatalog>> + Send;
    fn active_profile(&self) -> impl Future<Output = anyhow::Result<Option<ProfileId>>> + Send;
    fn terminal_lifecycle(
        &self,
    ) -> impl Future<Output = anyhow::Result<TerminalShellLifecycle>> + Send;
    /// Ends a multiplexer session, on this machine or through its host's own Mimux, and closes
    /// its saved tabs on every client; succeeds when the session is already gone.
    fn delete_session(
        &self,
        session: &HostSession,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
    /// Saves a session's tab for every client: after `insert_after`, a tab of the same project,
    /// or after the project's other tabs without one.
    fn open_tab(
        &self,
        profile: ProfileId,
        session: &HostSession,
        insert_after: Option<&HostSession>,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn close_tab(
        &self,
        profile: ProfileId,
        session: &HostSession,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
    /// Appends a project to the profile's members for every client.
    fn add_profile_project(
        &self,
        profile: ProfileId,
        project: &ProjectId,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
    /// Stores every saved tab of a project in the order of `sessions` for every client, unless
    /// its tabs or their order changed since this client saw them as `sessions_observed`.
    fn reorder_project_tabs(
        &self,
        project: &ProjectId,
        sessions: &[HostSession],
        sessions_observed: &[HostSession],
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
    /// Stores the profile's projects in the order of `projects` for every client, unless its
    /// projects or their order changed since this client saw them as `projects_observed`.
    fn reorder_profile_projects(
        &self,
        profile: ProfileId,
        projects: &[ProjectId],
        projects_observed: &[ProjectId],
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
}

/// Why the server did not send a host's wake packet.
#[derive(Debug, thiserror::Error)]
pub enum DesktopWakeError {
    #[error("the server refused to send the wake packet: {0}")]
    Refused(RemoteHostWakeRefusal),
    #[error(transparent)]
    Failed(#[from] anyhow::Error),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeTab {
    pub id: u64,
    pub key: String,
    /// The session a session tab shows; absent for the picker.
    pub session: Option<HostSession>,
    /// The title the tab shows, which can differ from the one requested while its bell rings.
    pub title: String,
}

#[derive(Clone, Debug)]
pub struct NativeSessionTab {
    pub key: String,
    pub session: HostSession,
    pub title: String,
    /// Absent when the catalog does not list the session.
    pub project: Option<NativeTabProject>,
}

/// The project a session tab belongs to, so renderers can group, color, mark, and title its tabs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeTabProject {
    pub id: ProjectId,
    pub name: ProjectName,
    pub appearance: ProjectAppearance,
}

/// Why a native tab closed, which decides what happens to its saved tab. Window teardown reports
/// no closes, so quitting keeps every saved tab.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTabCloseReason {
    /// The user closed the tab: its saved tab is removed and the session keeps running.
    User,
    /// The desktop closed the tab itself, so saved intent already reflects it.
    Controller,
    /// The terminal detached or its session ended: the saved tab stays, stopped, until reopened.
    Detached,
}

#[derive(Clone, Debug)]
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
