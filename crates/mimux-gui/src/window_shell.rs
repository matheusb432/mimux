//! The window's tabs and their terminals, without a toolkit.
//!
//! [`WindowShell`] answers the desktop's [`RenderRequest`]s against its [`WindowTabs`], starts a
//! [`TabTerminal`] for every created session tab, and reports user closes, detached terminals,
//! and the viewed session back as [`ShellEvent`]s. The GTK window draws its state and forwards
//! input; tests drive it headless.
//!
//! A closed tab retires: its terminal closes at once, and the shell keeps listing it as retiring
//! until both of its workers stopped, so the window frees the surface only afterwards. Notices a
//! retired or unknown tab sends later are ignored.

pub mod palette;
pub mod row;
pub mod tabs;

use std::collections::{HashMap, HashSet};

use mimux_application::ghostty::ports::{NativeTab, NativeTabCloseReason, NativeTabUpdate};
use mimux_models::{
    HostSession, ProfileId, RemoteHost, SessionName,
    ghostty::ActivationToken,
    terminal_activity::{TerminalSessionActivities, notices::TerminalActivityNotices},
    terminal_catalog::TerminalCatalog,
};
use mimux_terminal_engine::{EngineOptions, SurfaceLayout, TerminalDefaults};
use mimux_wire::terminal::{TerminalRejection, TerminalVisibility};
use tokio::sync::{mpsc, oneshot};

use self::{
    palette::{
        Palette, PaletteCommand, PaletteContext, PaletteEffect, PalettePage, PaletteReply,
        PaletteRequest, PaletteView, TabContext,
    },
    row::{HostBadge, TabLabel, TabRowEntry, project_runs},
    tabs::{ClosedTab, NativeTabId, Selection, UpdateTabsError, WindowTabs},
};
use crate::tab_terminal::{
    AttachmentState, ClipboardRequest, InputSettings, TabTerminal, TabTerminalEnd,
    TabTerminalEvent, TabTerminalEvents, TabTerminalOptions, TerminalSettings,
    TerminalStreamConnector,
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
    Present(Option<ActivationToken>, Reply<()>),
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
    /// The latest activity of this machine's tab sessions, for attention.
    Activity(TerminalSessionActivities),
    Status(DesktopStatus),
    /// The selected profile's terminal choices, which the palette lists.
    Catalog(TerminalCatalog),
    /// The desktop finished a palette request.
    Palette(PaletteReply),
    /// The scratch sessions running on this machine and configured hosts, which a window that
    /// keeps its own sessions can attach.
    ScratchSessions(Vec<HostSession>),
}

/// Whose sessions a window shows: the selected profile's saved tabs, or sessions the window keeps
/// itself, which belong to no profile.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowSessions {
    ProfileTabs,
    /// The palette then treats every project alike, and closing it may leave no session tab.
    Own,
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
    /// The palette asks the desktop; a [`ShellCommand::Palette`] answers.
    Palette(PaletteRequest),
    /// The session the window shows, which the server counts as viewed.
    Viewed(Option<SessionName>),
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

/// Why a session tab's terminal stopped while its tab stays open.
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
}

impl TabStop {
    /// `None` for a terminal the window closed itself.
    #[must_use]
    pub fn from_end(end: &TabTerminalEnd) -> Option<Self> {
        Some(match end {
            TabTerminalEnd::Closed => return None,
            TabTerminalEnd::SessionEnded => Self::SessionEnded,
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
    Present(Option<ActivationToken>),
    /// A tab's terminal asks for a clipboard; paste answers go to that tab's terminal.
    Clipboard(NativeTabId, ClipboardRequest),
}

/// Starts tab terminals; the composition root supplies the runtime and server.
pub struct TerminalLauncher {
    pub runtime: tokio::runtime::Handle,
    pub connector: TerminalStreamConnector,
    pub engine: EngineOptions,
    pub defaults: TerminalDefaults,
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
    viewed_reported: Option<SessionName>,
    status: DesktopStatus,
    catalog: Option<TerminalCatalog>,
    scratch_sessions: Vec<HostSession>,
    palette: Palette,
    /// Whether the palette showed at the last selection change.
    palette_shown: bool,
    /// The page a requested palette opens on once the desktop selects the picker.
    palette_page_requested: Option<PalettePage>,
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
                scratch_sessions: Vec::new(),
                palette: Palette::default(),
                // The startup picker shows the palette.
                palette_shown: true,
                palette_page_requested: None,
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
            ShellCommand::Status(status) => self.status = status,
            ShellCommand::Catalog(catalog) => self.catalog = Some(catalog),
            ShellCommand::Palette(reply) => {
                let effect = self.palette.reply(reply);
                self.apply_palette_effect(effect);
            }
            ShellCommand::ScratchSessions(sessions) => self.scratch_sessions = sessions,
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
            RenderRequest::Present(token, reply) => {
                let result = self
                    .guard()
                    .map(|()| self.effects.push(WindowEffect::Present(token)));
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
            // Appearance arrives with the renderer's own configuration.
            RenderRequest::Reload(reply) => {
                let _ = reply.send(self.guard());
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
        if let ClosedTab::Session(tab) = &closed {
            self.retire(tab.id());
        }
        self.after_selection();
        Some(closed)
    }

    /// The user closed a tab: a session tab's saved tab goes away; the picker closes only while
    /// something can take its place.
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

    /// Closes the picker, returning to the tab selected before it.
    pub fn dismiss_picker(&mut self) {
        if let Some(picker) = self.tabs.picker() {
            self.close_by_user(picker);
        }
    }

    /// Selects a tab; selecting a session tab closes the picker, which has no tab of its own.
    pub fn select(&mut self, id: NativeTabId) {
        let mut changed = self.tabs.select(id);
        if let Some(picker) = self.tabs.picker()
            && picker != id
            && self.tabs.session(id).is_some()
        {
            changed |= self.tabs.close(picker).is_some();
        }
        if changed {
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
        PaletteContext {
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
            hideable: self.picker_closable(),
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
        }
    }

    /// Asks the desktop to open a stopped tab's session again.
    pub fn reopen(&self, id: NativeTabId) {
        if self.closing {
            return;
        }
        if let Some(tab) = self.tabs.session(id) {
            let _ = self.events.send(ShellEvent::Open(tab.session().clone()));
        }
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
            .sessions()
            .iter()
            .map(tabs::SessionTab::id)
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

    /// The tab row's entries in tab order.
    #[must_use]
    pub fn tab_row(&self) -> Vec<TabRowEntry> {
        let sessions = self.tabs.sessions();
        let runs = project_runs(
            &sessions
                .iter()
                .map(tabs::SessionTab::project)
                .collect::<Vec<_>>(),
        );
        let selected = match self.tabs.selection() {
            Selection::Session(tab) => Some(tab.id()),
            Selection::Picker(_) => self.tabs.behind_picker().map(tabs::SessionTab::id),
            Selection::Nothing => None,
        };
        sessions
            .iter()
            .zip(runs)
            .map(|(tab, run)| TabRowEntry {
                id: tab.id(),
                label: TabLabel::new(tab.session(), tab.title()),
                host: tab.session().host().map(|host| HostBadge {
                    host: host.clone(),
                    offline: self.status.offline_hosts.contains(host),
                }),
                project: tab.project().cloned(),
                run,
                attention: self.attention(tab.id(), tab.session()),
                selected: selected == Some(tab.id()),
                stopped: self.stop(tab.id()).is_some(),
            })
            .collect()
    }

    fn attention(&self, id: NativeTabId, session: &HostSession) -> bool {
        self.bells.contains(&id)
            || (session.host().is_none()
                && self
                    .activity
                    .has_pending(std::slice::from_ref(session.name())))
    }

    /// The tab whose terminal the window shows, which stays shown behind the palette.
    fn shown(&self) -> Option<NativeTabId> {
        if !self.window_visible {
            return None;
        }
        match self.tabs.selection() {
            Selection::Session(tab) => Some(tab.id()),
            Selection::Picker(_) => self.tabs.behind_picker().map(tabs::SessionTab::id),
            Selection::Nothing => None,
        }
    }

    fn visibility(&self, id: NativeTabId) -> TerminalVisibility {
        if self.shown() == Some(id) {
            TerminalVisibility::Shown
        } else {
            TerminalVisibility::Hidden
        }
    }

    /// This machine's session the window shows; the server clears its attention everywhere.
    fn viewed(&self) -> Option<SessionName> {
        let tab = self.tabs.session(self.shown()?)?;
        if tab.session().host().is_some() || self.stop(tab.id()).is_some() {
            return None;
        }
        Some(tab.session().name().clone())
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
        if let Some(name) = &viewed {
            self.activity.mark_viewed(name);
        }
        if viewed != self.viewed_reported {
            self.viewed_reported.clone_from(&viewed);
            let _ = self.events.send(ShellEvent::Viewed(viewed));
        }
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
mod tests {
    use mimux_wire::terminal::TerminalRejection;

    use super::*;

    #[test]
    fn only_a_session_end_rejection_or_failure_stops_a_tab() {
        let missing = TerminalRejection::SessionNotFound {
            session_name: SessionName::try_new("alpha".to_owned()).unwrap(),
        };
        assert_eq!(TabStop::from_end(&TabTerminalEnd::Closed), None);
        assert_eq!(
            TabStop::from_end(&TabTerminalEnd::SessionEnded),
            Some(TabStop::SessionEnded)
        );
        assert_eq!(
            TabStop::from_end(&TabTerminalEnd::Rejected(missing)),
            Some(TabStop::SessionMissing)
        );
        assert_eq!(
            TabStop::from_end(&TabTerminalEnd::Rejected(TerminalRejection::OpenFailed)),
            Some(TabStop::AttachFailed)
        );
    }
}
