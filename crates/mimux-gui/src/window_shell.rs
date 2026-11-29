//! The window's tabs and their terminals, without a toolkit.
//!
//! [`WindowShell`] answers the desktop's [`RenderRequest`]s against its [`WindowTabs`], starts a
//! [`TabTerminal`](crate::tab_terminal::TabTerminal) for every created session tab, and reports
//! user closes, detached terminals, and the viewed session back as [`ShellEvent`]s. The GTK window
//! draws its state and forwards input; tests drive it headless. It also keeps which [side
//! panels](side_panel) the window shows.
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
//! [`tab_menu`], the [`catalog_editor`], and the [`agents`] panel, keeps the shell methods that
//! drive it beside its model in its own module, and so do the tab [`row`], [`tab_moves`], the
//! [`side_panel`]s, the [`status_card`], the Settings tab, tab navigation, and the tabs' terminals;
//! this one keeps the tabs, the desktop's requests, selection, visibility, and teardown.

pub mod agents;
pub mod catalog_editor;
mod desktop_messages;
pub mod host_monogram;
pub mod host_shelf;
pub mod host_wake;
pub mod local_shell;
pub mod lost_server;
pub mod palette;
pub mod profile_selector;
pub mod row;
pub mod settings_program;
mod settings_tab;
pub mod side_panel;
pub mod status_card;
pub mod tab_menu;
pub mod tab_moves;
mod tab_navigation;
pub mod tabs;
pub mod task_picker;
mod terminals;
pub mod uploads;

use std::collections::{HashMap, HashSet};

use mimux_application::ghostty::{
    open_desktop_session::OpenDesktopSession,
    ports::{NativeTabCloseReason, NativeTabUpdate},
};
use mimux_models::{
    HostSession, ProjectId, RemoteHost, terminal::SessionCompanion,
    terminal_activity::notices::TerminalActivityNotices, terminal_catalog::TerminalCatalog,
};
use mimux_wire::terminal::TerminalVisibility;
use tokio::sync::mpsc;

use self::{
    agents::{AgentReplyEffect, AgentsPanel},
    catalog_editor::CatalogEditor,
    palette::{Palette, PaletteOpening},
    profile_selector::ProfileSummaries,
    side_panel::{SidePanel, SidePanelSlot},
    status_card::EnterKey,
    tab_moves::TabMoveFailure,
    tabs::{ClosedTab, NativeTabId, Selection, WindowTabs},
    task_picker::TaskPicker,
    terminals::{NewTabFolder, TabRuntime},
    uploads::Uploads,
};
pub use self::{
    desktop_messages::{
        DesktopStatus, LaunchTabs, ProfileChoice, RenderError, RenderRequest, Reply,
        RequestedProfile, ScratchFolder, ShellCommand, ShellEvent,
    },
    tab_navigation::TabStep,
    terminals::{PendingBell, TabStop, TerminalLauncher, TerminalNotice, TerminalNotices},
};
use crate::{
    server_link::ServerReach,
    summon_context::SummonTab,
    tab_terminal::{ClipboardRequest, InputSettings},
    window_capabilities::WindowCapabilities,
};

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
    /// A session outside every project, such as one a thread resumed in or a new shell runs in,
    /// which the quake window shows, as it keeps such sessions; the toolkit asks it and reports a
    /// failure with [`WindowShell::quake_open_failed`].
    OpenInQuake(HostSession),
}

enum StartupTarget {
    Session(HostSession),
    Settings,
}

pub struct WindowShell {
    capabilities: WindowCapabilities,
    tabs: WindowTabs,
    terminals: HashMap<NativeTabId, TabRuntime>,
    /// Closed terminals whose workers have not stopped; their surfaces stay until they do.
    retiring: HashSet<NativeTabId>,
    launcher: TerminalLauncher,
    /// The configured input settings, which every terminal applies.
    input_settings: InputSettings,
    new_tab_folder: NewTabFolder,
    window_visible: bool,
    window_focus: WindowFocus,
    /// The shown tab on an away host that its owner asked for or was reading when the host went
    /// away, which stays shown with its card.
    away_tab_kept: Option<NativeTabId>,
    /// The host whose tabs a requested palette lists on its Hosts page.
    palette_host_requested: Option<RemoteHost>,
    activity: TerminalActivityNotices,
    bells: HashSet<NativeTabId>,
    /// Tabs whose attachment shows one of their session's companions, and which.
    companions_shown: HashMap<NativeTabId, SessionCompanion>,
    viewed_reported: Option<HostSession>,
    status: DesktopStatus,
    catalog: Option<TerminalCatalog>,
    /// The wakes of hosts the window asked for, as the desktop task last published them.
    host_wakes: Vec<host_wake::HostWake>,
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
    catalog_editor: CatalogEditor,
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
        capabilities: WindowCapabilities,
    ) -> (Self, TerminalNotices) {
        let (notices, notices_receiver) = terminals::notice_channel();
        (
            Self {
                capabilities,
                tabs: WindowTabs::with_startup_picker(),
                terminals: HashMap::new(),
                retiring: HashSet::new(),
                launcher,
                input_settings: InputSettings::default(),
                new_tab_folder: NewTabFolder::Inherited,
                window_visible: false,
                window_focus: WindowFocus::Elsewhere,
                away_tab_kept: None,
                palette_host_requested: None,
                activity: TerminalActivityNotices::default(),
                bells: HashSet::new(),
                companions_shown: HashMap::new(),
                viewed_reported: None,
                status: DesktopStatus::default(),
                catalog: None,
                host_wakes: Vec::new(),
                profile_summaries: ProfileSummaries::default(),
                server_reach: ServerReach::Reached,
                sessions_outside_projects: Vec::new(),
                target_awaiting_connection: None,
                agents: AgentsPanel::default(),
                side_panel: SidePanelSlot::new(capabilities.side_panels()),
                uploads: Uploads::default(),
                palette: Palette::default(),
                // The startup picker shows the palette.
                palette_shown: true,
                palette_requested: None,
                task_picker: Box::default(),
                catalog_editor: CatalogEditor::default(),
                enter_key: EnterKey::default(),
                tab_move_failure: None,
                tab_move_failures: 0,
                effects: Vec::new(),
                events,
                notices,
                closing: false,
            },
            notices_receiver,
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
            ShellCommand::Catalog(catalog) => {
                self.catalog_editor.observe(&catalog);
                let away_before = self.catalog.as_ref().map(|catalog| {
                    host_shelf::away_hosts(Some(catalog))
                        .iter()
                        .map(|unavailable| unavailable.host().clone())
                        .collect::<Vec<_>>()
                });
                self.catalog = Some(catalog);
                self.follow_away_hosts(away_before.as_deref());
            }
            ShellCommand::CatalogRead => self.catalog_read(),
            ShellCommand::HostWakes(wakes) => self.observe_host_wakes(wakes),
            ShellCommand::Palette(reply) => {
                let effect = self.palette.reply(reply);
                self.apply_palette_effect(effect);
            }
            ShellCommand::SessionsOutsideProjects(sessions) => {
                self.sessions_outside_projects = sessions;
            }
            ShellCommand::OpenInQuake(session) => {
                self.effects.push(WindowEffect::OpenInQuake(session));
            }
            ShellCommand::ProfileSummaries(summaries) => self.profile_summaries = summaries,
            ShellCommand::Agents(snapshot) => {
                self.agents.observe(snapshot);
                self.settle_agents_inbox();
            }
            ShellCommand::AgentThreads(history) => {
                self.agents.observe_threads(history);
                self.settle_agents_inbox();
            }
            ShellCommand::Usage(snapshot) => self.agents.observe_usage(snapshot),
            ShellCommand::Branches(snapshot) => self.agents.observe_branches(snapshot),
            ShellCommand::AppItems(feeds) => {
                self.agents.observe_app_items(feeds);
                self.settle_agents_inbox();
            }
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
                    AgentReplyEffect::OpenInQuake(session) => {
                        self.effects.push(WindowEffect::OpenInQuake(session));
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
            ShellCommand::CatalogEditor(reply) => self.catalog_editor_reply(reply),
            ShellCommand::RestoreTaskPicker(state) => self.restore_task_picker(state),
            ShellCommand::ServerConnected(connector) => self.server_connected(*connector),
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
            RenderRequest::ShowsLocalShell(reply) => {
                let result = self.guard().map(|()| self.shows_local_shell());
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
            self.show_tab(id);
        }
        let others = created.into_iter().filter(|id| Some(*id) != shown);
        for id in shown.into_iter().chain(others) {
            self.start_terminal(id);
        }
        self.after_selection();
    }

    fn close(&mut self, id: NativeTabId) -> Option<ClosedTab> {
        let closed = self.tabs.close(id)?;
        match &closed {
            ClosedTab::Session(tab) => self.retire(tab.id()),
            ClosedTab::LocalShell | ClosedTab::Settings => self.retire(id),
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
                session: tab.session().clone(),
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

    /// Selects a tab as its owner or the desktop asked, so a tab on an away host stays shown;
    /// selecting a session or Settings tab closes the picker, which has no tab of its own, when
    /// it may close.
    pub fn select(&mut self, id: NativeTabId) {
        self.keep_if_away(id);
        self.show_tab(id);
    }

    /// Selects a tab, which a tab on an away host gives up to the nearest tab the row shows
    /// unless [`Self::select`] asked for it.
    fn show_tab(&mut self, id: NativeTabId) {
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

    /// Whether closing the picker leaves the window something to show: a session tab, or, in a
    /// window keeping its own sessions, its session list.
    fn picker_closable(&self) -> bool {
        self.capabilities.keeps_own_sessions() || self.tabs.picker_closable()
    }

    /// Asks the desktop to open a stopped tab's session again; a stopped Settings tab runs its
    /// picker again in a new tab in its place, and a stopped local shell tab gives way to a new
    /// one.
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
        if self.tabs.is_local_shell(id) {
            self.reopen_local_shell(id);
            return;
        }
        if let Some(tab) = self.tabs.session(id) {
            self.send(ShellEvent::Open(OpenDesktopSession::new(
                tab.session().clone(),
            )));
        }
    }

    /// Asks the desktop to open `session`, attaching it or starting it in its project.
    pub fn open_session(&self, session: HostSession) {
        self.open(OpenDesktopSession::new(session));
    }

    fn open(&self, open: OpenDesktopSession) {
        self.send(ShellEvent::Open(open));
    }

    /// Asks the desktop for a new session outside every project on this machine, or on `host`,
    /// in `folder` there, right after `insert_after`'s tab, or else after its machine's last; an
    /// inherited folder reads as the home folder while new tabs start there.
    pub fn start_scratch(
        &self,
        host: Option<RemoteHost>,
        insert_after: Option<HostSession>,
        folder: ScratchFolder,
    ) {
        let folder = match folder {
            ScratchFolder::Inherited(_) if self.new_tab_folder == NewTabFolder::Home => {
                ScratchFolder::Home
            }
            folder => folder,
        };
        self.send(ShellEvent::StartScratch {
            host,
            insert_after,
            folder,
        });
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

    /// Whether the toolkit shows the window at all; a minimized window shows no tab.
    pub fn set_window_visible(&mut self, visible: bool) {
        if self.window_visible != visible {
            tracing::info!(visible, "window visibility changed");
            self.window_visible = visible;
            self.after_selection();
        }
    }

    /// Closes every terminal without reporting closes, so saved tabs survive the window, and
    /// refuses further requests, except that the card's last look is still saved. The window stays
    /// until [`Self::retired`] holds.
    pub fn teardown(&mut self) {
        if self.closing {
            return;
        }
        self.abandon_catalog_editor();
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

    /// Whether every closed terminal's workers stopped, and the desktop of a closing window stored
    /// the look chosen last.
    #[must_use]
    pub fn retired(&self) -> bool {
        self.retiring.is_empty() && !self.catalog_editor.stores_look_at_close()
    }

    /// The desktop stopped, so it stores nothing more.
    pub const fn desktop_stopped(&mut self) {
        self.catalog_editor.desktop_stopped();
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
        self.settle_away_selection();
        let palette_shown = matches!(self.tabs.selection(), Selection::Picker(_));
        if palette_shown != std::mem::replace(&mut self.palette_shown, palette_shown) {
            if palette_shown {
                self.task_picker.close();
                self.open_requested_palette();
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

/// Whether the window has the keyboard focus, so its owner may be reading the tab it shows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WindowFocus {
    Here,
    Elsewhere,
}

/// `text` cut to its first `chars_max` characters, as a field bounded in characters holds it.
fn truncated_to_chars(mut text: String, chars_max: usize) -> String {
    if let Some((cut, _)) = text.char_indices().nth(chars_max) {
        text.truncate(cut);
    }
    text
}

#[cfg(test)]
mod tests;
