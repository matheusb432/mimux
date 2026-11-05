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

pub mod agents;
pub mod host_monogram;
pub mod lost_server;
pub mod palette;
pub mod profile_selector;
pub mod row;
pub mod settings_program;
pub mod side_panel;
pub mod status_card;
pub mod tabs;
pub mod uploads;

use std::{
    collections::{HashMap, HashSet},
    os::unix::process::ExitStatusExt as _,
    path::PathBuf,
    process::ExitStatus,
    sync::Arc,
};

use mimux_application::ghostty::ports::{
    NativeTab, NativeTabCloseReason, NativeTabProject, NativeTabUpdate,
};
use mimux_models::{
    HostSession, ProfileId, ProjectAppearance, ProjectId, RemoteHost,
    agents::{
        AgentActivityRevision, AgentAnswer, AgentKey, AgentTaskId, AgentTime, AgentsSnapshot,
        SessionMark,
    },
    apps::{AppId, AppLink, AppName, items::AppFeed},
    claude_usage::ClaudeUsageSnapshot,
    terminal_activity::{TerminalSessionActivities, notices::TerminalActivityNotices},
    terminal_catalog::TerminalCatalog,
};
use mimux_terminal_engine::{EngineOptions, SurfaceLayout, TerminalDefaults};
use mimux_wire::terminal::{TerminalRejection, TerminalVisibility};
use tokio::sync::{mpsc, oneshot};

use self::{
    agents::{AgentReply, AgentRequest, AgentsPanel, AgentsPanelView, app_items::AppItemKey},
    lost_server::LostServerView,
    palette::{
        AppearanceOffer, Palette, PaletteCommand, PaletteContext, PaletteEffect, PalettePage,
        PaletteReply, PaletteRequest, PaletteView, SettingsOffer, TabContext,
    },
    profile_selector::{ProfileSelectorRow, ProfileSummaries, profile_selector_rows},
    row::{HostBadge, TabLabel, TabRowEntry, TabRowKey},
    settings_program::SettingsProgram,
    side_panel::{SidePanel, SidePanelSide, SidePanelSlot},
    status_card::{EnterKey, EnterOutcome, EnterPress, StatusCardAction},
    tabs::{ClosedTab, NativeTabId, SETTINGS_TITLE, Selection, UpdateTabsError, WindowTabs},
    uploads::{
        DropCardView, DropPlan, DropTab, TerminalReadiness, UnpastedTab, UploadBatchId,
        UploadReply, UploadRequest, UploadStatusView, Uploads,
    },
};
use crate::{
    server_link::ServerReach,
    tab_terminal::{
        AttachmentState, ClipboardRequest, InputSettings, ProgramTerminalOptions, TabTerminal,
        TabTerminalEnd, TabTerminalEvent, TabTerminalEvents, TabTerminalOptions, TerminalSettings,
        TerminalStreamConnector, UserInput,
    },
};

/// Bells, clipboard requests, and finished terminals waiting for the window; a full queue drops
/// bells and clipboard requests only.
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
    /// The scratch sessions running on this machine and configured hosts, which a window that
    /// keeps its own sessions can attach.
    ScratchSessions(Vec<HostSession>),
    /// Answers [`ShellEvent::SummarizeProfiles`].
    ProfileSummaries(ProfileSummaries),
    /// Every agent the server knows, for the Agents panel and the tabs' marks.
    Agents(AgentsSnapshot),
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
}

/// Whose sessions a window shows: the selected profile's saved tabs, or sessions the window keeps
/// itself, which belong to no profile.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowSessions {
    ProfileTabs,
    /// The palette then treats every project alike, and closing it may leave no session tab.
    Own,
}

impl WindowSessions {
    /// The side panels the window offers: a window keeping its own sessions, the quake, has no
    /// Agents sidebar.
    #[must_use]
    pub const fn side_panels(self) -> &'static [SidePanel] {
        match self {
            Self::ProfileTabs => &[SidePanel::Agents, SidePanel::Appearance],
            Self::Own => &[SidePanel::Appearance],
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
    Open(HostSession),
    /// The user asked for a new session outside every project on this machine, or on a host.
    StartScratch(Option<RemoteHost>),
    SelectProfile(String),
    /// The profile selector opened; a [`ShellCommand::ProfileSummaries`] answers, unless the
    /// window keeps its own sessions.
    SummarizeProfiles,
    /// The palette asks the desktop; a [`ShellCommand::Palette`] answers.
    Palette(PaletteRequest),
    /// The Agents panel asks the desktop; a [`ShellCommand::Agent`] answers.
    Agent(AgentRequest),
    /// Files dropped or picked need the desktop; [`ShellCommand::Upload`]s answer.
    Upload(UploadRequest),
    /// The session the window shows, which the server counts as viewed.
    Viewed(Option<HostSession>),
    /// The window is closing; the desktop stops without changing saved tabs.
    WindowClosing,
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
    Bell(NativeTabId),
    Clipboard(NativeTabId, ClipboardRequest),
    /// Both workers stopped.
    Finished(NativeTabId, TabTerminalEnd),
}

pub struct TerminalNotices(mpsc::Receiver<TerminalNotice>);

impl TerminalNotices {
    pub async fn next(&mut self) -> Option<TerminalNotice> {
        self.0.recv().await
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
    scratch_sessions: Vec<HostSession>,
    /// A session asked for before the desktop connected, which shows once it has.
    session_awaiting_connection: Option<HostSession>,
    agents: AgentsPanel,
    side_panel: SidePanelSlot,
    uploads: Uploads,
    palette: Palette,
    /// Whether the palette showed at the last selection change.
    palette_shown: bool,
    /// The page a requested palette opens on once the desktop selects the picker.
    palette_page_requested: Option<PalettePage>,
    enter_key: EnterKey,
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
                scratch_sessions: Vec::new(),
                session_awaiting_connection: None,
                agents: AgentsPanel::default(),
                side_panel: SidePanelSlot::new(sessions.side_panels()),
                uploads: Uploads::default(),
                palette: Palette::default(),
                // The startup picker shows the palette.
                palette_shown: true,
                palette_page_requested: None,
                enter_key: EnterKey::default(),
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
                    && let Some(session) = self.session_awaiting_connection.take()
                {
                    self.open_agent_session(session);
                }
            }
            ShellCommand::Catalog(catalog) => self.catalog = Some(catalog),
            ShellCommand::Palette(reply) => {
                let effect = self.palette.reply(reply);
                self.apply_palette_effect(effect);
            }
            ShellCommand::ScratchSessions(sessions) => self.scratch_sessions = sessions,
            ShellCommand::ProfileSummaries(summaries) => self.profile_summaries = summaries,
            ShellCommand::Agents(snapshot) => self.agents.observe(snapshot),
            ShellCommand::Usage(snapshot) => self.agents.observe_usage(snapshot),
            ShellCommand::AppItems(feeds) => self.agents.observe_app_items(feeds),
            ShellCommand::AppNames(names) => self.agents.observe_app_names(names),
            ShellCommand::Agent(reply) => {
                let open_failed = self.agents.reply(reply, agents::current_agent_time());
                // Only the panel's notice says why.
                if open_failed {
                    self.open_side_panel(SidePanel::Agents);
                }
            }
            ShellCommand::Upload(reply) => self.upload_reply(reply),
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

    const fn guard(&self) -> Result<(), RenderError> {
        if self.closing {
            return Err(RenderError::Closing);
        }
        Ok(())
    }

    fn update_tabs(&mut self, update: &NativeTabUpdate) -> Result<(), RenderError> {
        self.guard()?;
        let plan = self.tabs.plan_update(update, self.retiring.len())?;
        let applied = self.tabs.apply(plan);
        for tab in applied.closed {
            self.retire(tab.id());
        }
        for id in applied.created {
            self.start_terminal(id);
        }
        self.after_selection();
        Ok(())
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
        let runtime = match TabTerminal::start(
            &self.launcher.runtime,
            self.launcher.connector.clone(),
            options,
        ) {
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
            Err(error) => {
                tracing::warn!(%error, session = %tab.session(), "the tab terminal did not start");
                let _ = self.events.send(ShellEvent::Closed {
                    key: tab.key().to_owned(),
                    reason: NativeTabCloseReason::Detached,
                });
                TabRuntime {
                    terminal: None,
                    stop: Some(TabStop::TerminalFailed(error.to_string())),
                }
            }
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
            let _ = self.events.send(ShellEvent::Closed {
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
            });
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
            Err(reason) => {
                tracing::warn!(%reason, "the settings picker did not start");
                TabRuntime {
                    terminal: None,
                    stop: Some(TabStop::SettingsFailed(reason)),
                }
            }
        };
        self.terminals.insert(id, runtime);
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

    /// Asks the desktop for the picker, which shows the palette on its Sessions page.
    pub fn request_picker(&mut self) {
        self.request_palette(PalettePage::Sessions);
    }

    /// Shows the palette on `page`, asking the desktop for the picker when it is not shown.
    pub fn request_palette(&mut self, page: PalettePage) {
        if self.closing {
            return;
        }
        if self.palette_shown {
            let effect = self.palette.show_page(page);
            self.apply_palette_effect(effect);
        } else {
            self.palette_page_requested = Some(page);
            let _ = self.events.send(ShellEvent::NewTab);
        }
    }

    #[must_use]
    pub const fn palette_shown(&self) -> bool {
        self.palette_shown && !self.closing
    }

    /// What the palette shows; `None` while it is hidden.
    #[must_use]
    pub fn palette_view(&self) -> Option<PaletteView> {
        self.palette_shown()
            .then(|| self.palette.view(&self.palette_context()))
    }

    pub fn palette_command(&mut self, command: PaletteCommand) {
        if !self.palette_shown() {
            return;
        }
        // The context borrows the shell, so the palette steps out of it meanwhile.
        let mut palette = std::mem::take(&mut self.palette);
        let effect = palette.command(command, &self.palette_context());
        self.palette = palette;
        self.apply_palette_effect(effect);
    }

    /// Whether closing the picker leaves the window something to show: a session tab, or, in a
    /// window keeping its own sessions, its session list.
    fn picker_closable(&self) -> bool {
        self.sessions == WindowSessions::Own || self.tabs.picker_closable()
    }

    fn palette_context(&self) -> PaletteContext<'_> {
        let settings = match (&self.launcher.settings, self.tabs.settings()) {
            (None, _) => SettingsOffer::Unavailable,
            (Some(_), None) => SettingsOffer::Closed,
            (Some(_), Some(_)) => SettingsOffer::Open,
        };
        let appearance = if self.side_panel.is_shown(SidePanel::Appearance) {
            AppearanceOffer::Open
        } else {
            AppearanceOffer::Closed
        };
        PaletteContext {
            remote_agents: self.agents.remote_agents(),
            catalog: self.catalog.as_ref(),
            profile_id: self.status.profile_id,
            profile_bound: self.sessions == WindowSessions::ProfileTabs,
            tabs: self
                .tabs
                .sessions()
                .iter()
                .map(|tab| TabContext {
                    id: tab.id(),
                    session: tab.session(),
                    stopped: self.stop(tab.id()).is_some(),
                    program: TabLabel::new(tab.session(), tab.title()).program,
                })
                .collect(),
            hideable: self.picker_closable() || self.tabs.settings().is_some(),
            settings,
            appearance,
            upload: uploads::upload_offer(
                &self.drop_plan(self.tabs.shown_in_row(), None),
                self.catalog.as_ref(),
            ),
        }
    }

    fn apply_palette_effect(&mut self, effect: Option<PaletteEffect>) {
        match effect {
            None => {}
            Some(PaletteEffect::SelectTab(id)) => self.select(id),
            Some(PaletteEffect::CloseTab(id)) => self.close_by_user(id),
            Some(PaletteEffect::SelectProfile(profile)) => self.select_profile(profile.to_string()),
            Some(PaletteEffect::Request(request)) => {
                let _ = self.events.send(ShellEvent::Palette(request));
            }
            Some(PaletteEffect::Refresh) => {
                let _ = self.events.send(ShellEvent::NewTab);
            }
            Some(PaletteEffect::Hide) => self.dismiss_picker(),
            Some(PaletteEffect::OpenSettings) => {
                self.open_settings();
            }
            Some(PaletteEffect::ToggleAppearance) => {
                self.toggle_side_panel(SidePanel::Appearance);
                self.dismiss_picker();
            }
            Some(PaletteEffect::PickUploads) => self.pick_uploads(),
        }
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

    /// The session tab `id` names as files land on it, when the window shows one there.
    fn drop_tab(&self, id: Option<NativeTabId>) -> Option<DropTab<'_>> {
        let tab = self.tabs.session(id?)?;
        Some(DropTab {
            id: tab.id(),
            session: tab.session(),
            project: tab.project(),
            terminal: self.terminal_readiness(tab.id())?,
        })
    }

    /// Whether session tab `id`'s terminal can take a paste now; `None` once the tab closed.
    fn terminal_readiness(&self, id: NativeTabId) -> Option<TerminalReadiness> {
        self.tabs.session(id)?;
        let terminal = self.terminal(id).filter(|_| self.stop(id).is_none());
        Some(
            match terminal.map(|terminal| terminal.attachment().borrow().clone()) {
                Some(AttachmentState::Attached) => TerminalReadiness::Attached,
                Some(
                    AttachmentState::Connecting
                    | AttachmentState::Disconnected { .. }
                    | AttachmentState::Paused,
                ) => TerminalReadiness::Reconnecting,
                Some(AttachmentState::Ended(_)) | None => TerminalReadiness::Stopped,
            },
        )
    }

    fn drop_plan(&self, tab: Option<NativeTabId>, files: Option<usize>) -> DropPlan {
        uploads::drop_plan(self.drop_tab(tab), files, self.uploads.running())
    }

    /// The plan for files hovering over, or dropped on, the shown terminal.
    fn shown_drop_plan(&self, files: Option<usize>) -> DropPlan {
        self.drop_plan(self.tabs.shown_in_row(), files)
    }

    /// Files started hovering over the shown terminal; asks the desktop where its project's
    /// uploads land, for the drop card. Returns whether the terminal takes them.
    pub fn begin_drag(&mut self) -> bool {
        if self.closing {
            return false;
        }
        let plan = self.shown_drop_plan(None);
        if let Some(request) = self.uploads.begin_drag(&plan) {
            let _ = self.events.send(ShellEvent::Upload(request));
        }
        !matches!(plan, DropPlan::Refuse(_))
    }

    /// The toolkit read how many files hover; returns whether the shown terminal takes them.
    pub fn count_dragged_files(&mut self, files: usize) -> bool {
        self.uploads.count_dragged(files);
        self.drag_accepted()
    }

    /// Whether the shown terminal takes the files hovering over it.
    #[must_use]
    pub fn drag_accepted(&self) -> bool {
        !self.closing
            && self.uploads.dragging()
            && !matches!(
                self.shown_drop_plan(self.uploads.dragged_files()),
                DropPlan::Refuse(_)
            )
    }

    /// The files left the terminal without dropping.
    pub fn end_drag(&mut self) {
        self.uploads.end_drag();
    }

    /// What the card over the terminal says while files hover over it; `None` otherwise.
    #[must_use]
    pub fn drop_card(&self) -> Option<DropCardView> {
        if self.closing {
            return None;
        }
        let plan = self.shown_drop_plan(self.uploads.dragged_files());
        self.uploads.card(&plan, self.catalog.as_ref())
    }

    /// Files dropped on the shown terminal: they upload into its project, or their own paths are
    /// pasted into it. Returns whether the terminal took them.
    pub fn drop_files(&mut self, files: Vec<PathBuf>) -> bool {
        self.uploads.end_drag();
        let plan = self.shown_drop_plan(Some(files.len()));
        self.take_files(plan, files)
    }

    /// Files the user picked for `tab`, the tab shown when they asked; the status says why the
    /// tab no longer takes them. Picking nothing does nothing.
    pub fn upload_picked(&mut self, tab: NativeTabId, files: Vec<PathBuf>) {
        if self.closing || files.is_empty() {
            return;
        }
        match self.drop_plan(Some(tab), Some(files.len())) {
            DropPlan::Refuse(refusal) => self.uploads.refuse(&refusal),
            plan => {
                self.take_files(plan, files);
            }
        }
    }

    fn take_files(&mut self, plan: DropPlan, files: Vec<PathBuf>) -> bool {
        if self.closing || files.is_empty() {
            return false;
        }
        match plan {
            DropPlan::Upload(target) => {
                let request = self.uploads.start(target, files, self.catalog.as_ref());
                let _ = self.events.send(ShellEvent::Upload(request));
                true
            }
            DropPlan::PasteOriginal { tab, .. } => {
                let paths: Vec<String> = files
                    .iter()
                    .map(|file| file.to_string_lossy().into_owned())
                    .collect();
                self.paste(tab, uploads::pasted_paths(paths.iter().map(String::as_str)))
                    .is_ok()
            }
            DropPlan::Refuse(_) => false,
        }
    }

    /// Hides the palette and asks the toolkit which files to upload for the tab behind it.
    fn pick_uploads(&mut self) {
        let Some(tab) = self.tabs.shown_in_row() else {
            return;
        };
        self.dismiss_picker();
        self.effects.push(WindowEffect::PickFiles(tab));
    }

    /// Pastes `text` into `tab`'s terminal, as any paste, and gives the keyboard back to it
    /// when it shows; only an attached terminal takes it, since a reconnecting one drops input.
    fn paste(&mut self, tab: NativeTabId, text: String) -> Result<(), UnpastedTab> {
        if let Some(unpasted) = uploads::paste_blocker(self.terminal_readiness(tab)) {
            return Err(unpasted);
        }
        let paste = UserInput::Paste {
            text,
            confirmed: false,
        };
        self.terminal(tab)
            .ok_or(UnpastedTab::Stopped)?
            .input()
            .send(paste)
            .map_err(|_| UnpastedTab::Stopped)?;
        if self.tabs.shown_in_row() == Some(tab) {
            self.effects.push(WindowEffect::FocusTerminal);
        }
        Ok(())
    }

    /// Follows the desktop's upload reports, pasting a finished batch's stored paths into the tab
    /// its files landed on.
    fn upload_reply(&mut self, reply: UploadReply) {
        let Some(batch) = self.uploads.reply(reply) else {
            return;
        };
        let stored: Vec<&str> = batch.stored().collect();
        let pasted = if stored.is_empty() {
            Ok(())
        } else {
            self.paste(batch.target.tab, uploads::pasted_paths(stored))
        };
        self.uploads.report(&batch, pasted);
    }

    /// The running batch's progress, or the last batch's result, for the tab row's end.
    #[must_use]
    pub const fn upload_status(&self) -> Option<&UploadStatusView> {
        self.uploads.status()
    }

    /// Lets a finished batch's status go once it faded.
    pub fn clear_upload_status(&mut self, id: UploadBatchId) {
        self.uploads.clear_status(id);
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
            let _ = self.events.send(ShellEvent::Open(tab.session().clone()));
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
    /// or the palette or the lost-server panel covers it.
    fn shown_status_card_action(&self) -> Option<(NativeTabId, StatusCardAction)> {
        if self.closing
            || self.palette_shown()
            || matches!(self.server_reach, ServerReach::Lost { .. })
        {
            return None;
        }
        let id = self.tabs.shown_in_row()?;
        let runtime = self.terminals.get(&id)?;
        let attachment = runtime
            .terminal
            .as_ref()
            .map(|terminal| terminal.attachment().borrow().clone());
        StatusCardAction::for_tab(runtime.stop.as_ref(), attachment.as_ref())
            .map(|action| (id, action))
    }

    /// Asks the desktop to open `session`, attaching it or starting it in its project.
    pub fn open_session(&self, session: HostSession) {
        if !self.closing {
            let _ = self.events.send(ShellEvent::Open(session));
        }
    }

    /// Asks the desktop for a new session outside every project on this machine, or on `host`.
    pub fn start_scratch(&self, host: Option<RemoteHost>) {
        if !self.closing {
            let _ = self.events.send(ShellEvent::StartScratch(host));
        }
    }

    /// What the Agents sidebar draws at `now`.
    #[must_use]
    pub fn agents_panel(
        &self,
        now: AgentTime,
        usage_choices: &mimux_wire::usage_display::UsageDisplayChoices,
    ) -> AgentsPanelView {
        let mut view = self.agents.view(now, usage_choices);
        for row in view.rows_mut() {
            row.project = self.session_appearance(&row.session);
        }
        for item in view.items_mut() {
            if let Some(project) = &item.project {
                item.appearance = self.project_appearance(project);
            }
        }
        view
    }

    /// The appearance of `project` as the latest catalog says; the default one when it lists
    /// none of its sessions.
    fn project_appearance(&self, project: &ProjectId) -> ProjectAppearance {
        self.catalog
            .as_ref()
            .and_then(|catalog| {
                catalog
                    .sessions
                    .iter()
                    .find(|entry| entry.project == *project)
            })
            .map(|entry| entry.appearance.clone())
            .unwrap_or_default()
    }

    /// The appearance of the project that owns `session`, as its tab or else the latest catalog
    /// says; the default one when no project does.
    fn session_appearance(&self, session: &HostSession) -> ProjectAppearance {
        let from_tab = self
            .tabs
            .sessions()
            .iter()
            .find(|tab| tab.session() == session)
            .and_then(|tab| self.current_project(tab))
            .map(|project| project.appearance);
        from_tab
            .or_else(|| {
                let catalog = self.catalog.as_ref()?;
                let entry = catalog
                    .sessions
                    .iter()
                    .find(|entry| entry.session == *session)?;
                Some(entry.appearance.clone())
            })
            .unwrap_or_default()
    }

    /// How many agents wait on the owner or failed.
    #[must_use]
    pub fn agents_needing_owner(&self) -> usize {
        self.agents.needs_owner()
    }

    /// Answers an agent as the panel showed it at `revision`, unless an answer to it is in flight.
    pub fn answer_agent(
        &mut self,
        key: &AgentKey,
        revision: AgentActivityRevision,
        answer: AgentAnswer,
    ) {
        if self.closing {
            return;
        }
        if let Some(request) = self.agents.answer(key, revision, answer) {
            let _ = self.events.send(ShellEvent::Agent(request));
        }
    }

    /// Shows an agent's session: its tab while attached, otherwise the desktop opens it, which
    /// reattaches a stopped tab as the palette does.
    pub fn open_agent_session(&mut self, session: HostSession) {
        if self.closing {
            return;
        }
        let tab = self
            .tabs
            .sessions()
            .iter()
            .find(|tab| tab.session() == &session)
            .map(tabs::SessionTab::id);
        match tab {
            Some(id) if self.stop(id).is_none() => self.select(id),
            Some(_) | None => {
                let request = self.agents.open(session);
                let _ = self.events.send(ShellEvent::Agent(request));
            }
        }
    }

    /// Shows `session` as [`Self::open_agent_session`] does once the desktop connected, so a
    /// request from a launch survives the window's startup; a later request replaces one still
    /// waiting.
    pub fn open_session_when_connected(&mut self, session: HostSession) {
        if self.closing {
            return;
        }
        if self.status.connected {
            self.open_agent_session(session);
        } else {
            self.session_awaiting_connection = Some(session);
        }
    }

    /// Asks the item's app to show it at `link` in the app's own window.
    pub fn reveal_app_item(&mut self, item: &AppItemKey, link: AppLink) {
        if !self.closing {
            let request = self.agents.reveal(item, link);
            let _ = self.events.send(ShellEvent::Agent(request));
        }
    }

    /// Opens a linked task's popover and asks the desktop to read the task.
    pub fn show_agent_task(&mut self, id: AgentTaskId) {
        if !self.closing {
            let request = self.agents.show_task(id);
            let _ = self.events.send(ShellEvent::Agent(request));
        }
    }

    pub fn close_agent_task(&mut self) {
        self.agents.close_task();
    }

    /// Pins the session's agents to the top of the Agents sidebar, or unpins them.
    pub fn toggle_agent_pin(&mut self, session: HostSession) {
        self.agents.toggle_pin(session);
    }

    /// The sessions pinned to the top of the Agents sidebar, earliest first.
    #[must_use]
    pub fn pinned_agent_sessions(&self) -> &[HostSession] {
        self.agents.pinned_sessions()
    }

    /// Restores the pins a previous launch kept.
    pub fn restore_agent_pins(&mut self, sessions: impl IntoIterator<Item = HostSession>) {
        self.agents.restore_pins(sessions);
    }

    /// Asks the desktop for what the profile selector lists beyond the catalog.
    pub fn summarize_profiles(&self) {
        if !self.closing {
            let _ = self.events.send(ShellEvent::SummarizeProfiles);
        }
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

    pub fn select_profile(&self, profile: String) {
        if !self.closing {
            let _ = self.events.send(ShellEvent::SelectProfile(profile));
        }
    }

    /// Whether the toolkit shows the window at all; a minimized window shows no tab.
    pub fn set_window_visible(&mut self, visible: bool) {
        if self.window_visible != visible {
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
            TerminalNotice::Bell(id) => {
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
                    let _ = self.events.send(ShellEvent::Closed {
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
        if std::mem::replace(&mut self.closing, true) {
            return;
        }
        let ids: Vec<_> = self.terminals.keys().copied().collect();
        for id in ids {
            self.retire(id);
        }
        let _ = self.events.send(ShellEvent::WindowClosing);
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

    /// The running scratch sessions the desktop last published; empty unless it keeps its own
    /// sessions.
    #[must_use]
    pub fn scratch_sessions(&self) -> &[HostSession] {
        &self.scratch_sessions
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
                let page = self
                    .palette_page_requested
                    .take()
                    .unwrap_or(PalettePage::Sessions);
                let effect = self.palette.open(page);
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
            let _ = self.events.send(ShellEvent::Viewed(viewed));
        }
    }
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
                let _ = notices.try_send(TerminalNotice::Bell(id));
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
