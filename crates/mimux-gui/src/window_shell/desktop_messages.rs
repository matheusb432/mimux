//! What the desktop and the window send each other: the desktop's renderer requests and
//! commands, the window's events, and the status and launch tabs they carry.

use std::sync::Arc;

use mimux_application::ghostty::{
    move_desktop_tabs::MoveDesktopTabs,
    open_desktop_session::OpenDesktopSession,
    ports::{NativeSessionTab, NativeTab, NativeTabCloseReason, NativeTabUpdate},
};
use mimux_models::{
    HostSession, ProfileId, ProjectId, ProjectPath, RemoteHost,
    agents::{AgentThreadHistory, AgentsSnapshot},
    apps::{AppId, AppName, items::AppFeed},
    claude_usage::ClaudeUsageSnapshot,
    terminal_activity::TerminalSessionActivities,
    terminal_catalog::TerminalCatalog,
};
use tokio::sync::oneshot;

use super::{
    agents::{AgentReply, AgentRequest},
    catalog_editor::{CatalogEditorReply, CatalogEditorRequest},
    palette::{PaletteReply, PaletteRequest},
    profile_selector::ProfileSummaries,
    tabs::UpdateTabsError,
    task_picker::{TaskPickerReply, TaskPickerRequest, TaskPickerState},
    uploads::{UploadReply, UploadRequest},
};
use crate::{
    pane_folder::ShownTerminal, summon_context::SummonTab, tab_terminal::TerminalStreamConnector,
};

/// Where a new session outside every project starts on its machine.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ScratchFolder {
    Home,
    /// A folder the user chose, where the session starts or else fails to start.
    Chosen(ProjectPath),
    /// The folder of the pane this terminal shows, as `tab-inherit-working-directory` asks, or
    /// else the home folder when that folder is unknown or its machine refuses it.
    Inherited(ShownTerminal),
}

/// What the desktop asks of the window: its renderer port's requests, and what the port leaves
/// out.
pub enum RenderRequest {
    Tabs(Reply<Vec<NativeTab>>),
    UpdateTabs(NativeTabUpdate, Reply<()>),
    CreatePickerTab(Reply<()>),
    CloseTab(u64, Reply<()>),
    FocusTab(u64, Reply<()>),
    SetTabTitle(u64, String, Reply<()>),
    Reload(Reply<()>),
    /// Whether the window shows a local shell tab, which the desktop's tabs leave out.
    ShowsLocalShell(Reply<bool>),
}

pub type Reply<T> = oneshot::Sender<Result<T, RenderError>>;

#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    #[error("the window is closing")]
    Closing,
    #[error(transparent)]
    Tabs(#[from] UpdateTabsError),
}

/// Everything the desktop sends the window.
pub enum ShellCommand {
    Render(RenderRequest),
    /// The latest activity of the tab sessions on every host, for attention.
    Activity(TerminalSessionActivities),
    Status(DesktopStatus),
    /// The selected profile's terminal choices, which the palette lists.
    Catalog(TerminalCatalog),
    /// The desktop read its catalog again after the server named a change of profiles or projects,
    /// also one the catalog leaves out.
    CatalogRead,
    /// The wakes of hosts the window asked for, as they go.
    HostWakes(Vec<super::host_wake::HostWake>),
    /// The desktop finished a palette request.
    Palette(PaletteReply),
    /// The sessions outside every project running on this machine and configured hosts, which a
    /// window that keeps its own sessions can attach.
    SessionsOutsideProjects(Vec<HostSession>),
    /// The desktop started a session outside every project for a window that keeps no such
    /// sessions, which the quake window shows instead.
    OpenInQuake(HostSession),
    /// Answers [`ShellEvent::SummarizeProfiles`].
    ProfileSummaries(ProfileSummaries),
    /// Every agent the server knows, for the Agents panel and the tabs' marks.
    Agents(AgentsSnapshot),
    /// The agent thread history, for the Agents panel's zones.
    AgentThreads(AgentThreadHistory),
    /// Every Claude account's usage, for the Agents panel.
    Usage(ClaudeUsageSnapshot),
    /// Each configured app's items, in configuration order, for the Agents panel.
    AppItems(Vec<Arc<AppFeed>>),
    /// The configured apps' names, for their items' rows.
    AppNames(Vec<(AppId, AppName)>),
    /// Each project's branch state, for the Agents panel's Branches zone.
    Branches(gtl_models::projects::branches::ProjectBranchesSnapshot),
    /// The desktop finished an Agents panel request.
    Agent(AgentReply),
    /// The desktop read an upload destination, or an upload batch moved on.
    Upload(UploadReply),
    /// The desktop could not save a tab move and put the tabs back; says why.
    MoveFailed(String),
    /// The desktop read tasks or finished a dispatch for the task picker.
    TaskPicker(TaskPickerReply),
    /// The desktop answered a request of the card that edits profiles and projects.
    CatalogEditor(CatalogEditorReply),
    /// What the task picker remembered at a previous launch, which the desktop read as it
    /// started.
    RestoreTaskPicker(TaskPickerState),
    /// The server first answered a window that started without it; session tabs' streams open
    /// through this connector from now on.
    ServerConnected(Box<TerminalStreamConnector>),
}

/// The session tabs a window opens at launch, before it shows, in order, and the session it
/// shows.
#[derive(Clone, Debug)]
pub struct LaunchTabs {
    pub tabs: Vec<NativeSessionTab>,
    pub shown: Option<HostSession>,
}

/// What the window tells the desktop.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ShellEvent {
    /// A session tab closed for a reason other than the desktop's own request.
    Closed {
        key: String,
        /// The session the tab showed, which a task that keeps its own sessions goes by.
        session: HostSession,
        reason: NativeTabCloseReason,
    },
    /// The user asked for the session picker.
    NewTab,
    /// The user asked to open, or reopen, a session.
    Open(OpenDesktopSession),
    /// The user dropped tabs in a new order, which the window already shows; a
    /// [`ShellCommand::MoveFailed`] answers when the move did not save.
    MoveTabs(MoveDesktopTabs),
    /// The user asked for a new session outside every project on this machine, or on a host,
    /// in `folder` there, whose tab goes right after `insert_after`'s, or else after its
    /// machine's last.
    StartScratch {
        host: Option<RemoteHost>,
        insert_after: Option<HostSession>,
        folder: ScratchFolder,
    },
    /// The user asked for the project's next free numbered session on this machine, or on a
    /// host, which a window that keeps its own sessions starts; its tab goes right after
    /// `insert_after`'s, or else after its machine's last.
    StartProjectShell {
        project: ProjectId,
        host: Option<RemoteHost>,
        insert_after: Option<HostSession>,
    },
    /// The user asked for the project's own session on this machine, or on a host, which a
    /// window that keeps its own sessions attaches or starts there in a new tab after its
    /// machine's last.
    OpenProjectSession {
        project: ProjectId,
        host: Option<RemoteHost>,
    },
    /// The user asked to end a session from its tab's menu or the quake's session list; the
    /// session window's palette kills through [`ShellEvent::Palette`].
    Kill(HostSession),
    /// The window's own session list opened, so its sessions should be current.
    RefreshSessions,
    /// The user retried a tab on another host, so the server should try the hosts now.
    TryRemoteHosts,
    /// The user asked to wake a configured host; [`ShellCommand::HostWakes`] says how it goes.
    WakeHost(RemoteHost),
    SelectProfile(RequestedProfile),
    /// The profile selector opened; a [`ShellCommand::ProfileSummaries`] answers, unless the
    /// window keeps its own sessions.
    SummarizeProfiles,
    /// The palette asks the desktop; a [`ShellCommand::Palette`] answers.
    Palette(PaletteRequest),
    /// The Agents panel asks the desktop; a [`ShellCommand::Agent`] answers.
    Agent(AgentRequest),
    /// Files dropped or picked need the desktop; [`ShellCommand::Upload`]s answer.
    Upload(UploadRequest),
    /// The task picker asks the desktop; a [`ShellCommand::TaskPicker`] answers each fetch and
    /// dispatch.
    TaskPicker(TaskPickerRequest),
    /// The card that edits profiles and projects asks the desktop; a
    /// [`ShellCommand::CatalogEditor`] answers each request, in order.
    CatalogEditor(CatalogEditorRequest),
    /// The session the window shows, which the server counts as viewed.
    Viewed(Option<HostSession>),
    /// The Branches panel opened, so the server should fetch from GitHub soon.
    BranchesOpened,
    /// The user summoned the Ask window from the window in focus, which showed this tab, or from
    /// elsewhere; the Ask task shows the conversation it calls for.
    Summon(Option<SummonTab>),
    /// The window is closing; the desktop stops without changing saved tabs.
    WindowClosing,
}

/// The profile the user asked to switch to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RequestedProfile {
    /// A profile the window listed.
    Id(ProfileId),
    /// A profile's name or id as the user typed it, such as through the select-profile action;
    /// the desktop looks it up.
    NameOrId(String),
}

/// The desktop's connection and profile, for the window's header.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DesktopStatus {
    pub profiles: Vec<ProfileChoice>,
    pub profile_id: Option<ProfileId>,
    pub connected: bool,
    pub message: String,
    /// What the desktop is doing that the window waits on, such as starting the Ask window's
    /// conversation; empty while nothing is.
    pub activity: String,
    pub offline_hosts: Vec<RemoteHost>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileChoice {
    pub id: ProfileId,
    pub name: String,
}

impl DesktopStatus {
    #[must_use]
    pub fn profile_name(&self) -> Option<&str> {
        self.profiles
            .iter()
            .find(|profile| Some(profile.id) == self.profile_id)
            .map(|profile| profile.name.as_str())
    }
}
