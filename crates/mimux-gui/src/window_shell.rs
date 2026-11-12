//! The window's tabs and their terminals, without a toolkit.
//!
//! [`WindowShell`] answers the desktop's [`RenderRequest`]s against its [`WindowTabs`], starts a
//! [`TabTerminal`] for every created session tab, and reports user closes, detached terminals,
//! and the viewed session back as [`ShellEvent`]s. The GTK window draws its state and forwards
//! input; tests drive it headless. It also keeps which [side panels](side_panel) the window
//! shows.
//!
//! The Settings tab runs the [settings picker](settings_program) on a local pseudo-terminal. It
//! is the window's own: the shell reports nothing about it to the desktop, closes it when the
//! picker quits, and keeps it stopped with the reason when the picker cannot run.
//!
//! A closed tab retires: its terminal closes at once, and the shell keeps listing it as retiring
//! until both of its workers stopped, so the window frees the surface only afterwards. Notices a
//! retired or unknown tab sends later are ignored.
//!
//! Files dropped on the shown terminal, or picked for it from the palette, go where its session
//! decides, as [`uploads`] describes; the stored or original paths are pasted into that tab.
//!
//! Each feature over the tabs, such as the [`palette`], the [`task_picker`], [`uploads`], the
//! [`tab_menu`], and the [`agents`] panel, keeps the shell methods that drive it beside its model
//! in its own module; this one keeps the tabs, their terminals, selection, visibility, and
//! teardown.

pub mod agents;
pub mod host_monogram;
pub mod lost_server;
pub mod palette;
pub mod profile_selector;
pub mod row;
pub mod settings_program;
pub mod side_panel;
pub mod status_card;
pub mod tab_menu;
pub mod tab_moves;
pub mod tabs;
pub mod task_picker;
pub mod uploads;

use std::{
    collections::{HashMap, HashSet},
    os::unix::process::ExitStatusExt as _,
    process::ExitStatus,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use mimux_application::ghostty::{
    move_desktop_tabs::MoveDesktopTabs,
    open_desktop_session::OpenDesktopSession,
    ports::{NativeSessionTab, NativeTab, NativeTabCloseReason, NativeTabProject, NativeTabUpdate},
};
use mimux_models::{
    HostSession, ProfileId, ProjectId, RemoteHost,
    agents::{AgentThreadHistory, AgentsSnapshot, SessionMark},
    apps::{AppId, AppName, items::AppFeed},
    claude_usage::ClaudeUsageSnapshot,
    ghostty::config::keybind::CloseTabMode,
    terminal_activity::{TerminalSessionActivities, notices::TerminalActivityNotices},
    terminal_catalog::TerminalCatalog,
};
use mimux_terminal_engine::{EngineOptions, SurfaceLayout, TerminalDefaults};
use mimux_wire::terminal::{TerminalRejection, TerminalVisibility};
use tokio::sync::{mpsc, oneshot};

use self::{
    agents::{AgentReply, AgentReplyEffect, AgentRequest, AgentsPanel},
    lost_server::LostServerView,
    palette::{Palette, PaletteOpening, PaletteReply, PaletteRequest},
    profile_selector::{ProfileSelectorRow, ProfileSummaries, profile_selector_rows},
    row::{HostBadge, TabLabel, TabRowEntry, TabRowKey},
    settings_program::SettingsProgram,
    side_panel::{SidePanel, SidePanelSide, SidePanelSlot},
    status_card::{EnterKey, EnterOutcome, EnterPress, StatusCardAction},
    tab_moves::TabMoveFailure,
    tabs::{ClosedTab, NativeTabId, SETTINGS_TITLE, Selection, UpdateTabsError, WindowTabs},
    task_picker::{TaskPicker, TaskPickerReply, TaskPickerRequest, TaskPickerState},
    uploads::{UploadReply, UploadRequest, Uploads},
};
use crate::{
    server_link::ServerReach,
    summon_context::SummonTab,
    tab_terminal::{
        AttachmentState, ClipboardRequest, InputSettings, ProgramTerminalOptions, TabTerminal,
        TabTerminalEnd, TabTerminalEvent, TabTerminalEvents, TabTerminalOptions, TerminalSettings,
        TerminalStreamConnector,
    },
};

/// Bells, clipboard requests, and finished terminals waiting for the window; a full queue drops
/// bells and clipboard requests only. Each tab has at most one bell waiting, so a flood of bells
/// leaves room for the others.
const NOTICE_CAPACITY: usize = 64;

/// What the desktop asks of the window, mirroring its renderer port.
pub enum RenderRequest {
    Tabs(Reply<Vec<NativeTab>>),
    UpdateTabs(NativeTabUpdate, Reply<()>),
    CreatePickerTab(Reply<()>),
    CloseTab(u64, Reply<()>),
    FocusTab(u64, Reply<()>),
    SetTabTitle(u64, String, Reply<()>),
    Reload(Reply<()>),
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
    /// The desktop finished a palette request.
    Palette(PaletteReply),
    /// The sessions outside every project running on this machine and configured hosts, which a
    /// window that keeps its own sessions can attach.
    SessionsOutsideProjects(Vec<HostSession>),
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
    /// The desktop finished an Agents panel request.
    Agent(AgentReply),
    /// The desktop read an upload destination, or an upload batch moved on.
    Upload(UploadReply),
    /// The desktop could not save a tab move and put the tabs back; says why.
    MoveFailed(String),
    /// The desktop read tasks or finished a dispatch for the task picker.
    TaskPicker(TaskPickerReply),
    /// What the task picker remembered at a previous launch, which the desktop read as it
    /// started.
    RestoreTaskPicker(TaskPickerState),
}

/// The session tabs a window opens at launch, before it shows, in order, and the session it
/// shows.
#[derive(Clone, Debug)]
pub struct LaunchTabs {
    pub tabs: Vec<NativeSessionTab>,
    pub shown: Option<HostSession>,
}

/// Whose sessions a window shows: the selected profile's saved tabs, or sessions the window keeps
/// itself, which belong to no profile.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowSessions {
    ProfileTabs,
    /// The quake's sessions. The palette then treats every project alike, and closing it may leave
    /// no session tab.
    Own,
    /// The Ask window's conversations, which it keeps itself as the quake keeps its sessions.
    Conversations,
}

impl WindowSessions {
    /// The side panels the window offers: the quake and Ask windows have no Agents sidebar.
    #[must_use]
    pub const fn side_panels(self) -> &'static [SidePanel] {
        match self {
            Self::ProfileTabs => &[SidePanel::Agents, SidePanel::Appearance],
            Self::Own | Self::Conversations => &[SidePanel::Appearance],
        }
    }

    /// Whether the window keeps its sessions itself rather than showing a profile's tabs.
    #[must_use]
    pub const fn keeps_own_sessions(self) -> bool {
        match self {
            Self::ProfileTabs => false,
            Self::Own | Self::Conversations => true,
        }
    }
}

/// What the window tells the desktop.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ShellEvent {
    /// A session tab closed for a reason other than the desktop's own request.
    Closed {
        key: String,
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
    /// whose tab goes right after `insert_after`'s, or else after its machine's last.
    StartScratch {
        host: Option<RemoteHost>,
        insert_after: Option<HostSession>,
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
    /// The session the window shows, which the server counts as viewed.
    Viewed(Option<HostSession>),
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

/// Something a tab terminal's workers report to the window.
#[derive(Debug)]
pub enum TerminalNotice {
    Bell(NativeTabId, PendingBell),
    Clipboard(NativeTabId, ClipboardRequest),
    /// Both workers stopped.
    Finished(NativeTabId, TabTerminalEnd),
}

pub struct TerminalNotices(mpsc::Receiver<TerminalNotice>);

impl TerminalNotices {
    pub async fn next(&mut self) -> Option<TerminalNotice> {
        self.0.recv().await
    }

    /// Waits for a notice, then moves it and those already waiting into `batch`, up to `limit` in
    /// all; returns how many it moved, which is 0 only once the shell and every terminal are gone.
    pub async fn next_batch(&mut self, batch: &mut Vec<TerminalNotice>, limit: usize) -> usize {
        self.0.recv_many(batch, limit).await
    }
}

/// A tab's bell on its way to the window, which lets the tab ring again once the window handled
/// or dropped it. A bell only marks its tab, so the ones that ring meanwhile add nothing.
#[derive(Debug)]
pub struct PendingBell(Arc<AtomicBool>);

impl Drop for PendingBell {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Lets one bell of a tab wait for the window at a time.
#[derive(Debug, Default)]
struct BellGate(Arc<AtomicBool>);

impl BellGate {
    /// The bell to send, or none while the previous one still waits.
    fn ring(&self) -> Option<PendingBell> {
        (!self.0.swap(true, Ordering::AcqRel)).then(|| PendingBell(Arc::clone(&self.0)))
    }
}

/// Why a tab's terminal stopped while its tab stays open.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TabStop {
    /// The session exited or its client detached.
    SessionEnded,
    /// The session is not running.
    SessionMissing,
    /// The server could not attach the session.
    AttachFailed,
    /// The terminal failed; the message explains how.
    TerminalFailed(String),
    /// The Settings tab's picker could not run or failed; the message explains how.
    SettingsFailed(String),
}

impl TabStop {
    /// Why a session tab's terminal stopped; `None` for a terminal the window closed itself.
    #[must_use]
    pub fn from_end(end: &TabTerminalEnd) -> Option<Self> {
        Some(match end {
            TabTerminalEnd::Closed => return None,
            // Only the Settings tab runs a program.
            TabTerminalEnd::SessionEnded | TabTerminalEnd::ProgramFailed(_) => Self::SessionEnded,
            TabTerminalEnd::Rejected(TerminalRejection::SessionNotFound { .. }) => {
                Self::SessionMissing
            }
            TabTerminalEnd::Rejected(_) => Self::AttachFailed,
            TabTerminalEnd::TerminalFailed(error) => Self::TerminalFailed(error.to_string()),
        })
    }
}

struct TabRuntime {
    /// Absent when the terminal could not start.
    terminal: Option<TabTerminal>,
    stop: Option<TabStop>,
}

/// What the window does that only the toolkit can.
#[derive(Debug, Eq, PartialEq)]
pub enum WindowEffect {
    /// A tab's terminal asks for a clipboard; paste answers go to that tab's terminal.
    Clipboard(NativeTabId, ClipboardRequest),
    /// The desktop changed the appearance configuration, which the window loads at once rather
    /// than after its files settle.
    ReloadConfig,
    /// The user asked to upload files for this tab; the toolkit asks which, then answers with
    /// [`WindowShell::upload_picked`].
    PickFiles(NativeTabId),
    /// Paths reached the shown terminal, which takes the keyboard back.
    FocusTerminal,
    /// A thread resumed in this session outside every project, which the quake window shows, as
    /// it keeps such sessions; the toolkit asks it and reports a failure with
    /// [`WindowShell::quake_open_failed`].
    OpenInQuake(HostSession),
}

/// Starts tab terminals; the composition root supplies the runtime and server.
pub struct TerminalLauncher {
    pub runtime: tokio::runtime::Handle,
    pub connector: TerminalStreamConnector,
    pub engine: EngineOptions,
    pub defaults: TerminalDefaults,
    /// What the Settings tab runs; a window without one, such as the quake, has none.
    pub settings: Option<SettingsProgram>,
}

enum StartupTarget {
    Session(HostSession),
    Settings,
}

pub struct WindowShell {
    sessions: WindowSessions,
    tabs: WindowTabs,
    terminals: HashMap<NativeTabId, TabRuntime>,
    /// Closed terminals whose workers have not stopped; their surfaces stay until they do.
    retiring: HashSet<NativeTabId>,
    launcher: TerminalLauncher,
    /// The configured input settings, which every terminal applies.
    input_settings: InputSettings,
    window_visible: bool,
    activity: TerminalActivityNotices,
    bells: HashSet<NativeTabId>,
    viewed_reported: Option<HostSession>,
    status: DesktopStatus,
    catalog: Option<TerminalCatalog>,
    profile_summaries: ProfileSummaries,
    server_reach: ServerReach,
    sessions_outside_projects: Vec<HostSession>,
    /// The destination requested before the desktop finishes restoring its tabs.
    target_awaiting_connection: Option<StartupTarget>,
    agents: AgentsPanel,
    side_panel: SidePanelSlot,
    uploads: Uploads,
    palette: Palette,
    /// Whether the palette showed at the last selection change.
    palette_shown: bool,
    /// What a requested palette opens on once the desktop selects the picker.
    palette_requested: Option<PaletteOpening>,
    /// Boxed, since futures hold the shell across awaits and Clippy bounds their size.
    task_picker: Box<TaskPicker>,
    enter_key: EnterKey,
    /// Why the last tab move did not save, until it faded or the next move.
    tab_move_failure: Option<TabMoveFailure>,
    tab_move_failures: u64,
    effects: Vec<WindowEffect>,
    events: mpsc::UnboundedSender<ShellEvent>,
    notices: mpsc::Sender<TerminalNotice>,
    closing: bool,
}

impl WindowShell {
    /// The window opens on the startup picker. `events` reaches the desktop; it is unbounded
    /// because user actions and terminal ends, which the desktop drains as they come, fill it.
    #[must_use]
    pub fn new(
        launcher: TerminalLauncher,
        events: mpsc::UnboundedSender<ShellEvent>,
        sessions: WindowSessions,
    ) -> (Self, TerminalNotices) {
        let (notices, notices_receiver) = mpsc::channel(NOTICE_CAPACITY);
        (
            Self {
                sessions,
                tabs: WindowTabs::with_startup_picker(),
                terminals: HashMap::new(),
                retiring: HashSet::new(),
                launcher,
                input_settings: InputSettings::default(),
                window_visible: false,
                activity: TerminalActivityNotices::default(),
                bells: HashSet::new(),
                viewed_reported: None,
                status: DesktopStatus::default(),
                catalog: None,
                profile_summaries: ProfileSummaries::default(),
                server_reach: ServerReach::Reached,
                sessions_outside_projects: Vec::new(),
                target_awaiting_connection: None,
                agents: AgentsPanel::default(),
                side_panel: SidePanelSlot::new(sessions.side_panels()),
                uploads: Uploads::default(),
                palette: Palette::default(),
                // The startup picker shows the palette.
                palette_shown: true,
                palette_requested: None,
                task_picker: Box::default(),
                enter_key: EnterKey::default(),
                tab_move_failure: None,
                tab_move_failures: 0,
                effects: Vec::new(),
                events,
                notices,
                closing: false,
            },
            TerminalNotices(notices_receiver),
        )
    }

    pub fn handle(&mut self, command: ShellCommand) {
        match command {
            ShellCommand::Render(request) => self.render(request),
            ShellCommand::Activity(activities) => {
                let viewed = self.viewed();
                self.activity.observe(&activities, viewed.as_ref());
            }
            ShellCommand::Status(status) => {
                self.status = status;
                // The desktop restored its tabs before it reported the connection.
                if self.status.connected
                    && let Some(target) = self.target_awaiting_connection.take()
                {
                    self.open_startup_target(target);
                }
            }
            ShellCommand::Catalog(catalog) => self.catalog = Some(catalog),
            ShellCommand::Palette(reply) => {
                let effect = self.palette.reply(reply);
                self.apply_palette_effect(effect);
            }
            ShellCommand::SessionsOutsideProjects(sessions) => {
                self.sessions_outside_projects = sessions;
            }
            ShellCommand::ProfileSummaries(summaries) => self.profile_summaries = summaries,
            ShellCommand::Agents(snapshot) => self.agents.observe(snapshot),
            ShellCommand::AgentThreads(history) => self.agents.observe_threads(history),
            ShellCommand::Usage(snapshot) => self.agents.observe_usage(snapshot),
            ShellCommand::AppItems(feeds) => self.agents.observe_app_items(feeds),
            ShellCommand::AppNames(names) => self.agents.observe_app_names(names),
            ShellCommand::Agent(reply) => {
                match self.agents.reply(reply, agents::current_agent_time()) {
                    AgentReplyEffect::Nothing => {}
                    // Only the panel's notice says why.
                    AgentReplyEffect::OpenFailed => {
                        self.open_side_panel(SidePanel::Agents);
                    }
                    AgentReplyEffect::OpenResumed { session, kind } => {
                        self.open_resumed_session(session, kind);
                    }
                }
            }
            ShellCommand::Upload(reply) => self.upload_reply(reply),
            ShellCommand::MoveFailed(message) => {
                self.tab_move_failures += 1;
                self.tab_move_failure = Some(TabMoveFailure {
                    id: self.tab_move_failures,
                    message,
                });
            }
            ShellCommand::TaskPicker(reply) => self.task_picker_reply(reply),
            ShellCommand::RestoreTaskPicker(state) => self.restore_task_picker(state),
        }
    }

    fn render(&mut self, request: RenderRequest) {
        match request {
            RenderRequest::Tabs(reply) => {
                let tabs = self.guard().map(|()| self.tabs.inventory());
                let _ = reply.send(tabs);
            }
            RenderRequest::UpdateTabs(update, reply) => {
                let _ = reply.send(self.update_tabs(&update));
            }
            RenderRequest::CreatePickerTab(reply) => {
                let result = self.guard().map(|()| self.tabs.open_picker());
                self.after_selection();
                let _ = reply.send(result);
            }
            RenderRequest::CloseTab(id, reply) => {
                let result = self.guard().map(|()| self.close_requested(id));
                let _ = reply.send(result);
            }
            RenderRequest::FocusTab(id, reply) => {
                let result = self.guard().map(|()| self.focus_requested(id));
                let _ = reply.send(result);
            }
            RenderRequest::SetTabTitle(id, title, reply) => {
                let result = self.guard().and_then(|()| {
                    self.tabs
                        .find(id)
                        .map_or(Ok(false), |id| self.tabs.set_title(id, &title))?;
                    Ok(())
                });
                let _ = reply.send(result);
            }
            RenderRequest::Reload(reply) => {
                let result = self
                    .guard()
                    .map(|()| self.effects.push(WindowEffect::ReloadConfig));
                let _ = reply.send(result);
            }
        }
    }

    /// The desktop closed a tab itself, so saved intent already reflects it.
    fn close_requested(&mut self, id: u64) {
        if let Some(id) = self.tabs.find(id) {
            self.close(id);
        }
    }

    fn focus_requested(&mut self, id: u64) {
        if let Some(id) = self.tabs.find(id) {
            self.select(id);
        }
    }

    /// Tells the desktop `event` unless the window is closing. An event the desktop no longer
    /// takes goes unanswered: the desktop stops only by ending, and its end closes the window.
    fn send(&self, event: ShellEvent) {
        if !self.closing {
            let _ = self.events.send(event);
        }
    }

    /// Runs `act` on the part of the shell `part` names, which steps out of the shell meanwhile so
    /// `act` can also read the rest, such as to describe what the window shows behind it.
    fn with_lifted<P: Default, T>(
        &mut self,
        part: fn(&mut Self) -> &mut P,
        act: impl FnOnce(&mut P, &Self) -> T,
    ) -> T {
        let mut lifted = std::mem::take(part(self));
        let result = act(&mut lifted, self);
        *part(self) = lifted;
        result
    }

    const fn guard(&self) -> Result<(), RenderError> {
        if self.closing {
            return Err(RenderError::Closing);
        }
        Ok(())
    }

    fn update_tabs(&mut self, update: &NativeTabUpdate) -> Result<(), RenderError> {
        for id in self.apply_tab_update(update)? {
            self.start_terminal(id);
        }
        self.after_selection();
        Ok(())
    }

    /// Applies `update` to the tabs, retiring the closed tabs' terminals; returns the created
    /// tabs, whose terminals have not started.
    fn apply_tab_update(
        &mut self,
        update: &NativeTabUpdate,
    ) -> Result<Vec<NativeTabId>, RenderError> {
        self.guard()?;
        let plan = self.tabs.plan_update(update, self.retiring.len())?;
        let applied = self.tabs.apply(plan);
        for tab in applied.closed {
            self.retire(tab.id());
        }
        Ok(applied.created)
    }

    /// Opens a launch's tabs before the window shows, selecting the session it shows and starting
    /// that session's terminal before the others', so their streams attach while the window
    /// builds; the controller then finds them open.
    pub fn open_launch_tabs(&mut self, launch: LaunchTabs) {
        let update = NativeTabUpdate {
            close: Vec::new(),
            order: launch.tabs.iter().map(|tab| tab.key.clone()).collect(),
            create: launch.tabs,
        };
        let created = match self.apply_tab_update(&update) {
            Ok(created) => created,
            Err(error) => {
                tracing::warn!(%error, "the launch's tabs did not open");
                return;
            }
        };
        let shown = launch.shown.and_then(|shown| {
            created.iter().copied().find(|id| {
                self.tabs
                    .session(*id)
                    .is_some_and(|tab| *tab.session() == shown)
            })
        });
        if let Some(id) = shown {
            self.select(id);
        }
        let others = created.into_iter().filter(|id| Some(*id) != shown);
        for id in shown.into_iter().chain(others) {
            self.start_terminal(id);
        }
        self.after_selection();
    }

    fn start_terminal(&mut self, id: NativeTabId) {
        let Some(tab) = self.tabs.session(id) else {
            return;
        };
        let options = TabTerminalOptions {
            target: tab.session().clone(),
            engine: self.launcher.engine,
            defaults: self.launcher.defaults.clone(),
            visibility: self.visibility(id),
        };
        let started = TabTerminal::start(
            &self.launcher.runtime,
            self.launcher.connector.clone(),
            options,
        )
        .map_err(|error| {
            tracing::warn!(%error, session = %tab.session(), "the tab terminal did not start");
            self.send(ShellEvent::Closed {
                key: tab.key().to_owned(),
                reason: NativeTabCloseReason::Detached,
            });
            TabStop::TerminalFailed(error.to_string())
        });
        self.adopt_terminal(id, started);
    }

    /// Keeps tab `id`'s terminal, which takes the window's settings and forwards its notices; a
    /// terminal that did not start leaves the tab stopped with the reason.
    fn adopt_terminal(
        &mut self,
        id: NativeTabId,
        started: Result<(TabTerminal, TabTerminalEvents), TabStop>,
    ) {
        let runtime = match started {
            Ok((terminal, events)) => {
                terminal.set_settings(self.terminal_settings());
                self.launcher.runtime.spawn(forward_notices(
                    id,
                    terminal.finished(),
                    events,
                    self.notices.clone(),
                ));
                TabRuntime {
                    terminal: Some(terminal),
                    stop: None,
                }
            }
            Err(stop) => TabRuntime {
                terminal: None,
                stop: Some(stop),
            },
        };
        self.terminals.insert(id, runtime);
    }

    /// Applies a configuration's terminal settings to every running terminal and to those started
    /// later, as when it reloads.
    pub fn set_terminal_settings(&mut self, settings: TerminalSettings) {
        self.launcher.defaults = settings.defaults;
        self.input_settings = settings.input;
        let settings = self.terminal_settings();
        for terminal in self
            .terminals
            .values()
            .filter_map(|runtime| runtime.terminal.as_ref())
        {
            terminal.set_settings(settings.clone());
        }
    }

    fn terminal_settings(&self) -> TerminalSettings {
        TerminalSettings {
            defaults: self.launcher.defaults.clone(),
            input: self.input_settings,
        }
    }

    /// Closes the tab's terminal and keeps its surface listed until both workers stop.
    fn retire(&mut self, id: NativeTabId) {
        self.uploads.tab_closed(id);
        self.bells.remove(&id);
        if let Some(runtime) = self.terminals.remove(&id)
            && let Some(terminal) = runtime.terminal
        {
            terminal.close();
            if !matches!(*terminal.attachment().borrow(), AttachmentState::Ended(_)) {
                self.retiring.insert(id);
            }
        }
    }

    fn close(&mut self, id: NativeTabId) -> Option<ClosedTab> {
        let closed = self.tabs.close(id)?;
        match &closed {
            ClosedTab::Session(tab) => self.retire(tab.id()),
            ClosedTab::Settings => self.retire(id),
            ClosedTab::Picker => {}
        }
        self.after_selection();
        Some(closed)
    }

    /// The user closed a tab: a session tab's saved tab goes away, the Settings tab hangs its
    /// picker up, and the picker closes only while something can take its place.
    pub fn close_by_user(&mut self, id: NativeTabId) {
        if self.closing || (Some(id) == self.tabs.picker() && !self.picker_closable()) {
            return;
        }
        if let Some(ClosedTab::Session(tab)) = self.close(id) {
            self.send(ShellEvent::Closed {
                key: tab.key().to_owned(),
                reason: NativeTabCloseReason::User,
            });
        }
    }

    /// Closes the picker, returning to the tab selected before it. While no session tab can take
    /// its place, the picker stays for the desktop and the Settings tab, when open, shows instead.
    pub fn dismiss_picker(&mut self) {
        let Some(picker) = self.tabs.picker() else {
            return;
        };
        if self.picker_closable() {
            self.close_by_user(picker);
        } else if let Some(settings) = self.tabs.settings() {
            self.select(settings);
        }
    }

    /// Selects a tab; selecting a session or Settings tab closes the picker, which has no tab of
    /// its own, when it may close.
    pub fn select(&mut self, id: NativeTabId) {
        let mut changed = self.tabs.select(id);
        if let Some(picker) = self.tabs.picker()
            && picker != id
            && self.tabs.in_row(id)
            && self.picker_closable()
        {
            changed |= self.tabs.close(picker).is_some();
        }
        if changed {
            self.after_selection();
        }
    }

    /// Ghostty's `previous_tab` and `next_tab`, which wrap around the tab row; returns whether the
    /// selected tab changed, so with one tab the key reaches the program.
    pub fn step_tab(&mut self, step: TabStep) -> bool {
        let current = self.tabs.selected_in_row();
        match adjacent_tab(&self.tabs.row(), current, step) {
            Some(id) if Some(id) != current => {
                self.select(id);
                true
            }
            _ => false,
        }
    }

    /// Ghostty's `goto_tab`: a one-based position, where positions past the last select the last;
    /// returns whether the selected tab changed.
    pub fn goto_tab(&mut self, position: usize) -> bool {
        match tab_at(&self.tabs.row(), position) {
            Some(id) if self.tabs.selected_in_row() != Some(id) => {
                self.select(id);
                true
            }
            _ => false,
        }
    }

    /// Ghostty's `close_tab` over the tab row, where the Settings tab follows the session tabs;
    /// closing this tab while the palette shows dismisses the palette. Returns whether a tab
    /// closed or the palette went away.
    pub fn close_tabs(&mut self, mode: CloseTabMode) -> bool {
        let row = self.tabs.row();
        let closing: Vec<_> = match (mode, self.tabs.selection()) {
            (CloseTabMode::This, Selection::Session(tab)) => vec![tab.id()],
            (CloseTabMode::This, Selection::Settings(id)) => vec![id],
            (CloseTabMode::This, Selection::Picker(_)) => {
                self.dismiss_picker();
                return !self.palette_shown();
            }
            (CloseTabMode::This, Selection::Nothing) => return false,
            (CloseTabMode::Other, _) => {
                let Some(current) = self.tabs.shown_in_row() else {
                    return false;
                };
                row.into_iter().filter(|id| *id != current).collect()
            }
            (CloseTabMode::Right, _) => {
                let Some(current) = self.tabs.shown_in_row() else {
                    return false;
                };
                row.into_iter()
                    .skip_while(|id| *id != current)
                    .skip(1)
                    .collect()
            }
        };
        for id in &closing {
            self.close_by_user(*id);
        }
        !closing.is_empty()
    }

    /// Selects the Settings tab, first opening it after the session tabs, which starts the
    /// settings picker. Returns whether the Settings tab shows: a window without one, such as the
    /// quake, opens none.
    pub fn open_settings(&mut self) -> bool {
        if self.closing || self.launcher.settings.is_none() {
            return false;
        }
        let id = match self.tabs.settings() {
            Some(id) => id,
            None => match self.tabs.add_settings(self.retiring.len()) {
                Ok(id) => {
                    self.start_settings(id);
                    id
                }
                Err(error) => {
                    tracing::warn!(%error, "the Settings tab did not open");
                    return false;
                }
            },
        };
        self.select(id);
        true
    }

    /// Runs the settings picker for the Settings tab; a picker that cannot start leaves the tab
    /// stopped with the reason.
    fn start_settings(&mut self, id: NativeTabId) {
        let Some(program) = &self.launcher.settings else {
            return;
        };
        let started = program
            .command()
            .map_err(|error| error.to_string())
            .and_then(|command| {
                let options = ProgramTerminalOptions {
                    engine: self.launcher.engine,
                    defaults: self.launcher.defaults.clone(),
                };
                TabTerminal::start_program(&self.launcher.runtime, &command, options)
                    .map_err(|error| format!("`{command}` did not start: {error}"))
            })
            .map_err(|reason| {
                tracing::warn!(%reason, "the settings picker did not start");
                TabStop::SettingsFailed(reason)
            });
        self.adopt_terminal(id, started);
    }

    /// The picker quitting closes its tab; a failure keeps the tab, stopped with the reason.
    fn settings_finished(&mut self, id: NativeTabId, end: &TabTerminalEnd) {
        let reason = match end {
            TabTerminalEnd::Closed => return,
            TabTerminalEnd::SessionEnded => {
                self.close(id);
                return;
            }
            TabTerminalEnd::ProgramFailed(status) => {
                format!("the settings picker {}", exit_description(*status))
            }
            TabTerminalEnd::TerminalFailed(error) => format!("the terminal failed: {error}"),
            // Only server streams reject a terminal.
            TabTerminalEnd::Rejected(_) => "the terminal was refused".to_owned(),
        };
        if let Some(runtime) = self.terminals.get_mut(&id) {
            runtime.stop = Some(TabStop::SettingsFailed(reason));
            self.after_selection();
        }
    }

    /// Whether closing the picker leaves the window something to show: a session tab, or, in a
    /// window keeping its own sessions, its session list.
    fn picker_closable(&self) -> bool {
        self.sessions.keeps_own_sessions() || self.tabs.picker_closable()
    }

    /// The panel `side` shows.
    #[must_use]
    pub const fn side_panel(&self, side: SidePanelSide) -> Option<SidePanel> {
        self.side_panel.shown(side)
    }

    #[must_use]
    pub fn shows_side_panel(&self, panel: SidePanel) -> bool {
        self.side_panel.is_shown(panel)
    }

    /// Shows `panel` in place of the one shown on its side; false when the window does not offer
    /// it or is closing.
    pub fn open_side_panel(&mut self, panel: SidePanel) -> bool {
        !self.closing && self.side_panel.open(panel)
    }

    /// Hides `panel` while it shows, and otherwise shows it on its side; false when the window
    /// does not offer it or is closing.
    pub fn toggle_side_panel(&mut self, panel: SidePanel) -> bool {
        !self.closing && self.side_panel.toggle(panel)
    }

    /// Hides `panel` while it shows, giving the terminal its side's width.
    pub fn close_side_panel(&mut self, panel: SidePanel) {
        self.side_panel.close(panel);
    }

    /// Asks the desktop to open a stopped tab's session again; a stopped Settings tab runs its
    /// picker again in a new tab in its place.
    pub fn reopen(&mut self, id: NativeTabId) {
        if self.closing {
            return;
        }
        if self.tabs.settings() == Some(id) {
            if self.stop(id).is_some() {
                self.close(id);
                self.open_settings();
            }
            return;
        }
        if let Some(tab) = self.tabs.session(id) {
            self.send(ShellEvent::Open(OpenDesktopSession::new(
                tab.session().clone(),
            )));
        }
    }

    /// Enter went down: where it goes, which may be the action of the shown tab's status card.
    pub fn press_enter(&mut self, press: EnterPress) -> EnterOutcome {
        let offer = self.shown_status_card_action();
        self.enter_key.press(press, offer)
    }

    /// Enter went up, or the window lost the keyboard and with it Enter's release.
    pub const fn release_enter(&mut self) {
        self.enter_key.release();
    }

    /// The shown tab and the action its status card offers; none while the card offers nothing,
    /// or a picker or the lost-server panel covers it.
    fn shown_status_card_action(&self) -> Option<(NativeTabId, StatusCardAction)> {
        if self.closing
            || self.palette_shown()
            || self.task_picker_shown()
            || matches!(self.server_reach, ServerReach::Lost { .. })
        {
            return None;
        }
        let id = self.tabs.shown_in_row()?;
        self.status_card_action(id).map(|action| (id, action))
    }

    /// What the status card of tab `id` offers, whether or not it shows.
    fn status_card_action(&self, id: NativeTabId) -> Option<StatusCardAction> {
        let runtime = self.terminals.get(&id)?;
        let attachment = runtime
            .terminal
            .as_ref()
            .map(|terminal| terminal.attachment().borrow().clone());
        StatusCardAction::for_tab(runtime.stop.as_ref(), attachment.as_ref())
    }

    /// Reattaches tab `id`'s disconnected terminal without waiting for its backoff.
    pub fn retry(&self, id: NativeTabId) {
        if let Some(terminal) = self.terminal(id) {
            terminal.retry_now();
        }
    }

    /// Asks the desktop to open `session`, attaching it or starting it in its project.
    pub fn open_session(&self, session: HostSession) {
        self.open(OpenDesktopSession::new(session));
    }

    fn open(&self, open: OpenDesktopSession) {
        self.send(ShellEvent::Open(open));
    }

    /// Shows the row's tabs in the order `drop` leaves them and asks the desktop to save it,
    /// forgetting why an earlier move failed. A window that keeps its own sessions moves none.
    pub fn move_tabs(&mut self, drop: MoveDesktopTabs) {
        if self.closing || self.sessions != WindowSessions::ProfileTabs {
            return;
        }
        let tabs: Vec<(HostSession, Option<ProjectId>)> = self
            .tabs
            .sessions()
            .iter()
            .map(|tab| {
                (
                    tab.session().clone(),
                    self.current_project(tab).map(|project| project.id),
                )
            })
            .collect();
        if let Some(order) = tab_moves::moved_order(&tabs, &drop) {
            self.tabs.arrange_sessions(&order);
        }
        self.tab_move_failure = None;
        self.send(ShellEvent::MoveTabs(drop));
    }

    /// Why the last tab move did not save, for the tab row's end.
    #[must_use]
    pub const fn tab_move_failure(&self) -> Option<&TabMoveFailure> {
        self.tab_move_failure.as_ref()
    }

    /// Lets a tab move's failure go once it faded.
    pub fn clear_tab_move_failure(&mut self, id: u64) {
        if self
            .tab_move_failure
            .as_ref()
            .is_some_and(|failure| failure.id == id)
        {
            self.tab_move_failure = None;
        }
    }

    /// Asks the desktop for a new session outside every project on this machine, or on `host`,
    /// right after `insert_after`'s tab, or else after its machine's last.
    pub fn start_scratch(&self, host: Option<RemoteHost>, insert_after: Option<HostSession>) {
        self.send(ShellEvent::StartScratch { host, insert_after });
    }

    /// Asks the desktop for the project's next free numbered session on this machine, or on
    /// `host`, right after `insert_after`'s tab, or else after its machine's last.
    pub fn start_project_shell(
        &self,
        project: ProjectId,
        host: Option<RemoteHost>,
        insert_after: Option<HostSession>,
    ) {
        self.send(ShellEvent::StartProjectShell {
            project,
            host,
            insert_after,
        });
    }

    /// Asks the desktop for the project's own session on this machine, or on `host`, attached
    /// or started there, in a new tab.
    pub fn open_project_session(&self, project: ProjectId, host: Option<RemoteHost>) {
        self.send(ShellEvent::OpenProjectSession { project, host });
    }

    /// Asks the desktop to end `session` on its machine.
    pub fn kill_session(&self, session: HostSession) {
        self.send(ShellEvent::Kill(session));
    }

    /// Asks the Ask task for the conversation of `tab`, the tab the user viewed when they
    /// summoned the Ask window.
    pub fn summon(&self, tab: Option<SummonTab>) {
        self.send(ShellEvent::Summon(tab));
    }

    /// Asks the desktop to read its sessions again.
    pub fn refresh_sessions(&self) {
        self.send(ShellEvent::RefreshSessions);
    }

    /// Shows `session` as [`Self::open_agent_session`] does once the desktop connected, so a
    /// request from a launch survives the window's startup; a later request replaces one still
    /// waiting.
    pub fn open_session_when_connected(&mut self, session: HostSession) {
        self.open_when_connected(StartupTarget::Session(session));
    }

    pub fn open_settings_when_connected(&mut self) {
        self.open_when_connected(StartupTarget::Settings);
    }

    fn open_when_connected(&mut self, target: StartupTarget) {
        if self.closing {
            return;
        }
        if self.status.connected {
            self.open_startup_target(target);
        } else {
            self.target_awaiting_connection = Some(target);
        }
    }

    fn open_startup_target(&mut self, target: StartupTarget) {
        match target {
            StartupTarget::Session(session) => self.open_agent_session(session),
            StartupTarget::Settings => {
                self.open_settings();
            }
        }
    }

    /// Asks the desktop for what the profile selector lists beyond the catalog.
    pub fn summarize_profiles(&self) {
        self.send(ShellEvent::SummarizeProfiles);
    }

    /// Follows the window's connection to its server. Once the server answers again, every tab
    /// terminal reattaches at once instead of waiting out its own backoff.
    pub fn set_server_reach(&mut self, reach: ServerReach) {
        let regained = reach == ServerReach::Reached && self.server_reach != reach;
        self.server_reach = reach;
        if regained {
            self.retry_terminals();
        }
    }

    /// Reattaches every disconnected tab terminal without waiting for its backoff.
    pub fn retry_terminals(&self) {
        for terminal in self
            .terminals
            .values()
            .filter_map(|runtime| runtime.terminal.as_ref())
        {
            terminal.retry_now();
        }
    }

    /// The panel the window shows while it cannot reach its server; `local_host` names this
    /// machine.
    #[must_use]
    pub fn lost_server(&self, local_host: &str) -> Option<LostServerView> {
        LostServerView::new(
            &self.server_reach,
            local_host,
            self.tabs.sessions().iter().map(|tab| tab.session().host()),
        )
    }

    /// The profile selector's rows, in the catalog's order.
    #[must_use]
    pub fn profile_selector(&self) -> Vec<ProfileSelectorRow> {
        self.catalog.as_ref().map_or_else(Vec::new, |catalog| {
            profile_selector_rows(
                catalog,
                self.status.profile_id,
                self.tabs.sessions().len(),
                &self.profile_summaries,
            )
        })
    }

    pub fn select_profile(&self, profile: RequestedProfile) {
        self.send(ShellEvent::SelectProfile(profile));
    }

    /// Whether the toolkit shows the window at all; a minimized window shows no tab.
    pub fn set_window_visible(&mut self, visible: bool) {
        if self.window_visible != visible {
            tracing::info!(visible, "window visibility changed");
            self.window_visible = visible;
            self.after_selection();
        }
    }

    /// Lays out the shown tab's terminal for its resized surface; later tabs start with it.
    pub fn resize(&mut self, id: NativeTabId, layout: SurfaceLayout) {
        self.launcher.engine.layout = layout;
        if let Some(terminal) = self.terminal(id) {
            terminal.set_layout(layout);
        }
    }

    pub fn terminal_notice(&mut self, notice: TerminalNotice) {
        match notice {
            TerminalNotice::Bell(id, _pending) => {
                if self.terminals.contains_key(&id) && self.shown() != Some(id) {
                    self.bells.insert(id);
                }
            }
            TerminalNotice::Clipboard(id, request) => {
                if !self.closing && self.terminals.contains_key(&id) {
                    self.effects.push(WindowEffect::Clipboard(id, request));
                }
            }
            TerminalNotice::Finished(id, end) => {
                if self.retiring.remove(&id) {
                    return;
                }
                if self.tabs.settings() == Some(id) {
                    self.settings_finished(id, &end);
                    return;
                }
                let Some(stop) = TabStop::from_end(&end) else {
                    return;
                };
                let Some(runtime) = self.terminals.get_mut(&id) else {
                    return;
                };
                runtime.stop = Some(stop);
                if let Some(tab) = self.tabs.session(id) {
                    self.send(ShellEvent::Closed {
                        key: tab.key().to_owned(),
                        reason: NativeTabCloseReason::Detached,
                    });
                }
                self.after_selection();
            }
        }
    }

    /// Closes every terminal without reporting closes, so saved tabs survive the window, and
    /// refuses further requests. The window stays until [`Self::retired`] holds.
    pub fn teardown(&mut self) {
        if self.closing {
            return;
        }
        self.send(ShellEvent::WindowClosing);
        self.closing = true;
        let ids: Vec<_> = self.terminals.keys().copied().collect();
        for id in ids {
            self.retire(id);
        }
    }

    #[must_use]
    pub const fn is_closing(&self) -> bool {
        self.closing
    }

    /// Whether every closed terminal's workers stopped.
    #[must_use]
    pub fn retired(&self) -> bool {
        self.retiring.is_empty()
    }

    /// Tabs whose surfaces must stay: open tabs and those still retiring.
    #[must_use]
    pub fn surface_ids(&self) -> Vec<NativeTabId> {
        let mut ids: Vec<_> = self
            .tabs
            .row()
            .into_iter()
            .filter(|id| !self.closing || self.retiring.contains(id))
            .collect();
        let retiring: Vec<_> = self
            .retiring
            .iter()
            .filter(|id| !ids.contains(id))
            .copied()
            .collect();
        ids.extend(retiring);
        ids
    }

    #[must_use]
    pub fn terminal(&self, id: NativeTabId) -> Option<&TabTerminal> {
        if self.closing {
            return None;
        }
        self.terminals.get(&id)?.terminal.as_ref()
    }

    #[must_use]
    pub fn stop(&self, id: NativeTabId) -> Option<&TabStop> {
        self.terminals.get(&id)?.stop.as_ref()
    }

    #[must_use]
    pub const fn tabs(&self) -> &WindowTabs {
        &self.tabs
    }

    #[must_use]
    pub const fn status(&self) -> &DesktopStatus {
        &self.status
    }

    /// The terminal choices the desktop last published.
    #[must_use]
    pub const fn catalog(&self) -> Option<&TerminalCatalog> {
        self.catalog.as_ref()
    }

    /// The running sessions outside every project the desktop last published; empty unless it
    /// keeps its own sessions.
    #[must_use]
    pub fn sessions_outside_projects(&self) -> &[HostSession] {
        &self.sessions_outside_projects
    }

    pub fn take_effects(&mut self) -> Vec<WindowEffect> {
        std::mem::take(&mut self.effects)
    }

    /// The tab row's entries in tab order: the session tabs, then the Settings tab, which names no
    /// host or project.
    #[must_use]
    pub fn tab_row(&self) -> Vec<TabRowEntry> {
        let selected = self.tabs.shown_in_row();
        let settings = self.tabs.settings().map(|id| TabRowEntry {
            id,
            key: TabRowKey::Settings,
            label: TabLabel {
                primary: SETTINGS_TITLE.to_owned(),
                program: None,
            },
            host: None,
            project: None,
            mark: self.bells.contains(&id).then_some(SessionMark::Attention),
            selected: selected == Some(id),
            stopped: self.stop(id).is_some(),
        });
        self.tabs
            .sessions()
            .iter()
            .map(|tab| {
                let project = self.current_project(tab);
                TabRowEntry {
                    id: tab.id(),
                    key: TabRowKey::Session(tab.session().clone()),
                    label: TabLabel::new(tab.session(), tab.title())
                        .for_project(tab.session(), project.as_ref()),
                    host: tab.session().host().map(|host| HostBadge {
                        host: host.clone(),
                        offline: self.status.offline_hosts.contains(host),
                    }),
                    project,
                    mark: self.mark(tab.id(), tab.session()),
                    selected: selected == Some(tab.id()),
                    stopped: self.stop(tab.id()).is_some(),
                }
            })
            .chain(settings)
            .collect()
    }

    /// The tab's project as the latest catalog describes it, so appearance changes reach tabs
    /// already open.
    fn current_project(&self, tab: &tabs::SessionTab) -> Option<NativeTabProject> {
        let project = tab.project()?;
        let current = self.catalog.as_ref().and_then(|catalog| {
            catalog
                .sessions
                .iter()
                .find(|entry| entry.project == project.id)
        });
        Some(current.map_or_else(
            || project.clone(),
            |entry| NativeTabProject {
                id: entry.project.clone(),
                name: entry.project_name.clone(),
                appearance: entry.appearance.clone(),
            },
        ))
    }

    fn mark(&self, id: NativeTabId, session: &HostSession) -> Option<SessionMark> {
        let attention_pending =
            self.bells.contains(&id) || self.activity.has_pending(std::slice::from_ref(session));
        SessionMark::new(self.agents.session_agents(session), attention_pending)
    }

    /// The tab whose terminal the window shows, which stays shown behind the palette.
    fn shown(&self) -> Option<NativeTabId> {
        if !self.window_visible {
            return None;
        }
        self.tabs.shown_in_row()
    }

    fn visibility(&self, id: NativeTabId) -> TerminalVisibility {
        if self.shown() == Some(id) {
            TerminalVisibility::Shown
        } else {
            TerminalVisibility::Hidden
        }
    }

    /// The attached session the window shows; the server clears its attention everywhere.
    fn viewed(&self) -> Option<HostSession> {
        let tab = self.tabs.session(self.shown()?)?;
        if self.stop(tab.id()).is_some() {
            return None;
        }
        Some(tab.session().clone())
    }

    /// Reports real visibility to every terminal, clears the shown tab's attention, and tells
    /// the desktop which session the window shows.
    fn after_selection(&mut self) {
        if self.closing {
            return;
        }
        let palette_shown = matches!(self.tabs.selection(), Selection::Picker(_));
        if palette_shown != std::mem::replace(&mut self.palette_shown, palette_shown) {
            if palette_shown {
                self.task_picker.close();
                let opening = self.palette_requested.take().unwrap_or_default();
                let effect = self.with_lifted(
                    |shell| &mut shell.palette,
                    |palette, shell| palette.open(opening, &shell.palette_context()),
                );
                self.apply_palette_effect(effect);
            } else {
                self.palette.reset();
            }
        }
        let ids: Vec<_> = self.terminals.keys().copied().collect();
        for id in ids {
            let visibility = self.visibility(id);
            if let Some(terminal) = self.terminal(id) {
                terminal.set_visibility(visibility);
            }
        }
        if let Some(shown) = self.shown() {
            self.bells.remove(&shown);
        }
        let viewed = self.viewed();
        if let Some(session) = &viewed {
            self.activity.mark_viewed(session);
        }
        if viewed != self.viewed_reported {
            self.viewed_reported.clone_from(&viewed);
            self.send(ShellEvent::Viewed(viewed));
        }
        self.follow_task_picker_context();
    }
}

/// A step through the tab row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TabStep {
    Previous,
    Next,
}

/// The tab `step` reaches from `current`, wrapping around; from no tab, the first or last.
fn adjacent_tab<T: Copy + PartialEq>(tabs: &[T], current: Option<T>, step: TabStep) -> Option<T> {
    let last = tabs.len().checked_sub(1)?;
    let index = match (
        current.and_then(|current| tabs.iter().position(|tab| *tab == current)),
        step,
    ) {
        (None, TabStep::Next) => 0,
        (None, TabStep::Previous) => last,
        (Some(index), TabStep::Next) => {
            if index == last {
                0
            } else {
                index + 1
            }
        }
        (Some(index), TabStep::Previous) => index.checked_sub(1).unwrap_or(last),
    };
    tabs.get(index).copied()
}

/// The tab at a one-based `position`, or the last for positions past it; none for `0`.
fn tab_at<T: Copy>(tabs: &[T], position: usize) -> Option<T> {
    let index = position.checked_sub(1)?;
    tabs.get(index).or_else(|| tabs.last()).copied()
}

/// How a failed program ended, such as `exited with status 2`.
fn exit_description(status: ExitStatus) -> String {
    match (status.code(), status.signal()) {
        (Some(code), _) => format!("exited with status {code}"),
        (None, Some(signal)) => format!("was stopped by signal {signal}"),
        (None, None) => format!("ended with {status}"),
    }
}

/// Forwards a tab terminal's bells and clipboard requests, then its end once both workers stopped.
async fn forward_notices(
    id: NativeTabId,
    finished: impl Future<Output = TabTerminalEnd>,
    mut events: TabTerminalEvents,
    notices: mpsc::Sender<TerminalNotice>,
) {
    tokio::pin!(finished);
    let bells = BellGate::default();
    let mut events_open = true;
    loop {
        let event = tokio::select! {
            end = &mut finished => {
                let _ = notices.send(TerminalNotice::Finished(id, end)).await;
                return;
            }
            event = events.next(), if events_open => event,
        };
        match event {
            Some(TabTerminalEvent::Bell) => {
                if let Some(pending) = bells.ring() {
                    let _ = notices.try_send(TerminalNotice::Bell(id, pending));
                }
            }
            Some(TabTerminalEvent::Clipboard(request)) => {
                let _ = notices.try_send(TerminalNotice::Clipboard(id, request));
            }
            None => events_open = false,
        }
    }
}

#[cfg(test)]
mod tests;
