//! The session window: draws the [`WindowShell`] and forwards input and toolkit state to it. The
//! quake role draws the same shell without a header or frame, with the tab row along its bottom
//! edge and its session list over the terminal. Both show the shell's side panel in a
//! [slot](SidePanelView) beside the terminal; the session window shows its Agents sidebar in a
//! [column](crate::agents_column::AgentsColumn) over the terminal's start edge and its header
//! and tab row in a [band](crate::top_bar) over its top edge, each with glass over the terminal's
//! picture. The Ask role draws its one conversation without a frame, under a row naming it. Each
//! role builds and draws its chrome in its module: [`main_chrome`], [`quake_chrome`], and
//! [`ask_chrome`].
//!
//! Desktop commands and terminal notices reach the shell on the GTK main thread through local
//! futures, and the window redraws from a [`WindowView`] after each batch. Closing tears the shell
//! down and keeps the window, so no surface is freed before its workers stop, until every
//! terminal retired or a deadline passed. Keys reach the window's Ghostty keybindings, which
//! [`keybindings`] performs, once Enter had the chance to perform the action of the shown tab's
//! status card; the configuration reloads when its files change. Files dragged
//! over the terminal, or chosen in the file dialog the palette opens, reach the shell, which
//! decides where they go.

mod ask_chrome;
mod batches;
mod expiry;
mod keybindings;
mod keyboard;
mod launch;
mod main_chrome;
mod quake_chrome;
mod quake_dock;
mod visibility;

use std::{
    cell::{Cell, RefCell},
    num::NonZeroU32,
    ops::ControlFlow,
    path::PathBuf,
    rc::{Rc, Weak},
    time::Duration,
};

use gtk4::{gdk, gio, glib, prelude::*};
use mimux_application::ghostty::move_desktop_tabs::MoveDesktopTabs;
use mimux_client::local_server::usage_display;
use mimux_gui::{
    key_classes::{is_enter, is_plain},
    path_hover::MarkedPath,
    quake::{
        dock_bus::QuakeDockBus,
        list::{QuakeContext, QuakeListCommand},
    },
    server_link::{ServerLink, ServerReach},
    session_window_state::{SessionWindowState, SessionWindowStateFile, SessionWindowStateWriter},
    summon_context::{SummonContext, SummonTab},
    tab_terminal::{ClipboardRequest, TabTerminal},
    task_picker_keys::{TaskPickerKey, task_picker_key},
    window_shell::{
        RequestedProfile, ShellCommand, TerminalNotice, TerminalNotices, WindowEffect, WindowShell,
        agents::current_agent_time,
        palette::{PaletteCommand, PalettePage},
        side_panel::{SidePanel, SidePanelSide},
        status_card::{EnterOutcome, EnterPress},
        tab_menu::TabMenuCommand,
        tabs::NativeTabId,
        task_picker::TaskPickerCommand,
        uploads::{DROPPED_FILES_MAX, UploadBatchId, UploadStatusState, UploadStatusView},
    },
};
use mimux_models::{HostSession, connections::ConfiguredServerPort, ghostty::ActivationToken};
use mimux_terminal_engine::SurfaceLayout;
use mimux_terminal_renderer::font::ContentScale;
use tokio::sync::{mpsc, watch};

use self::{
    ask_chrome::{AskChrome, ask_window_size},
    expiry::Expiry,
    keyboard::{KeyboardHolders, KeyboardMoment, KeyboardTarget, Surface, keyboard_target},
    main_chrome::{MainChrome, MainStage},
    quake_chrome::QuakeChrome,
    visibility::{MonitorPresence, SurfaceMonitors},
};
use crate::{
    agents_column::{COLUMN_WIDTH_DEFAULT_PX, ColumnChange},
    agents_panel::AgentsPanelCommand,
    agents_resume_modal::ResumeModal,
    appearance_panel_widget::{AppearanceHooks, AppearanceLink, AppearancePanelWidget},
    backend::WindowLink,
    config_reload::ConfigReload,
    content_area::ContentArea,
    glass_look::{self, BandGlass, ColumnGlass, GlassLook},
    host_edge::{HostEdge, HostEdgeBand},
    instance,
    launch_timing::{LaunchStep, LaunchTiming},
    lost_server_panel::{LostServerCommand, LostServerHandler, StartState},
    overlay_layer::{OverlayLayer, PanelBackdrop},
    server_start::{self, ServerStart},
    session_palette::SessionPalette,
    side_panel_view::{SidePanelView, SlotChange},
    stage_card_glass::{CardBackdrop, StageCardGlass},
    style::{self, ChromeColors},
    surface_layout::{self, SurfacePixels},
    tab_actions::TabAction,
    tab_row::tab_menu::TabMenuHooks,
    task_picker_view::TaskPickerOverlay,
    terminal_clipboard,
    upload_feedback::{DragEvent, DropCard, drop_target},
    window_role::WindowRole,
    window_view::{ChromeSource, ChromeView, Page, WindowView},
};

/// Bounds how long a closing window waits for its terminals' workers.
const RETIREMENT_DURATION_MAX: Duration = Duration::from_secs(3);
/// How often an open Agents panel redraws its elapsed times, which count minutes.
const AGENTS_REDRAW_INTERVAL: Duration = Duration::from_secs(15);
/// How long a finished upload's status stays before it fades; failures stay longer, so their
/// tooltip can be read.
const UPLOAD_SUCCEEDED_DURATION: Duration = Duration::from_secs(5);
const UPLOAD_FAILED_DURATION: Duration = Duration::from_secs(10);

/// What a window role draws around its terminal.
enum Chrome {
    Main(MainChrome),
    Quake(QuakeChrome),
    Ask(AskChrome),
}

/// The application's stateful actions whose state the window keeps current.
pub(crate) struct WindowActions {
    /// Selects a profile by name or id; its state is the selected profile's id.
    pub(crate) profile: gio::SimpleAction,
    /// Its state is the window's [`SummonContext`].
    pub(crate) context: gio::SimpleAction,
}

/// Receives the files chosen for a tab in the file dialog; none when the dialog was dismissed.
type FilesPicked = Rc<dyn Fn(NativeTabId, Vec<PathBuf>)>;

pub(crate) struct SessionWindow {
    window: gtk4::ApplicationWindow,
    /// Shows menus and details over the whole window.
    layer: OverlayLayer,
    host_edge: HostEdgeBand,
    shell: RefCell<WindowShell>,
    /// Whether the compositor shows the window on a monitor, which the toplevel state can miss.
    monitors: Rc<SurfaceMonitors<gdk::Monitor>>,
    chrome: Chrome,
    content: ContentArea,
    slot: SidePanelView,
    palette: Rc<SessionPalette>,
    /// Shows the session window's task picker; other windows never open it.
    task_picker: Rc<TaskPickerOverlay>,
    drop_card: DropCard,
    files_picked: FilesPicked,
    /// Clears a finished upload's status once it has shown long enough.
    upload_status_expiry: Expiry<UploadBatchId>,
    actions: WindowActions,
    server_link: ServerLink,
    page_shown: Cell<Option<Page>>,
    style: style::Stylesheet,
    config_reload: Rc<ConfigReload>,
    /// Where the window remembers whether its Agents panel is open; the quake has none.
    window_state: Option<SessionWindowStateWriter>,
    /// The server's port, whose quake window shows resumed sessions outside every project.
    port: ConfiguredServerPort,
    /// The launch's timing, until the window reports it.
    launch: RefCell<Option<LaunchTiming>>,
    /// The quake's dock in the GNOME Shell extension; other windows have none.
    quake_bus: RefCell<Option<Rc<QuakeDockBus>>>,
}

impl SessionWindow {
    pub(crate) fn new(
        application: &libadwaita::Application,
        role: WindowRole,
        link: WindowLink,
        actions: WindowActions,
        launch: Option<LaunchTiming>,
    ) -> Rc<Self> {
        let WindowLink {
            mut shell,
            notices,
            commands,
            desktop,
            terminal,
            config_source,
            config_files,
            server_link,
            window_state,
            appearance,
            files,
            port,
        } = link;
        let column_width = restore_remembered_state(&mut shell, window_state.as_ref());
        let colors = ChromeColors::from_config(&terminal.ghostty);
        let ask_size = ask_window_size(&terminal);
        let session = Rc::new_cyclic(|session: &Weak<Self>| {
            let content_area = ContentArea::new(
                terminal,
                Rc::new(weak_handler(session, Self::surface_resized)),
                lost_server_handler(session.clone()),
            );
            content_area.set_binding_window(Rc::new(keybindings::SessionBindings(session.clone())));
            let config_reload = ConfigReload::new(
                config_source,
                &config_files,
                weak_handler(session, Self::apply_config),
            );
            content_area
                .widget()
                .add_controller(drop_target(Rc::new(weak_handler(session, Self::drag))));
            let (stage, layer, host_edge) = stage_and_layer(session, &content_area);
            let (chrome, window, slot) = match role {
                WindowRole::Main => {
                    let (main, window, slot) = MainChrome::new(
                        session,
                        application,
                        &actions.profile,
                        MainStage {
                            stage: &stage,
                            content: &content_area,
                            column_width,
                        },
                        &layer,
                        files,
                    );
                    (Chrome::Main(main), window, slot)
                }
                WindowRole::Quake => {
                    let (quake, window, slot) =
                        QuakeChrome::new(session, application, &stage, &content_area, &layer);
                    (Chrome::Quake(quake), window, slot)
                }
                WindowRole::Ask => {
                    let (ask, window, slot) =
                        AskChrome::new(application, &stage, &content_area, &layer, ask_size);
                    (Chrome::Ask(ask), window, slot)
                }
            };
            add_appearance_panel(session, &slot, &layer, appearance);
            let cards = stage_cards(session, &stage);
            let style = style::load(&WidgetExt::display(&window), colors);
            style::show_window_background(&window, colors);
            Self {
                window,
                layer,
                host_edge,
                shell: RefCell::new(shell),
                monitors: SurfaceMonitors::for_surface(weak_handler(
                    session,
                    Self::monitors_changed,
                )),
                chrome,
                content: content_area,
                slot,
                palette: cards.palette,
                task_picker: cards.task_picker,
                drop_card: cards.drop_card,
                files_picked: files_picked_handler(session.clone()),
                upload_status_expiry: Expiry::new(weak_handler(session, Self::clear_upload_status)),
                actions,
                server_link: server_link.clone(),
                page_shown: Cell::new(None),
                style,
                config_reload,
                window_state: window_state.map(SessionWindowStateFile::into_writer),
                port,
                launch: RefCell::new(launch),
                quake_bus: RefCell::default(),
            }
        });
        session.install_actions();
        session.connect_window();
        session.follow_launch();
        session.follow_desktop(commands, notices, desktop);
        session.refresh();
        session
    }

    /// Follows the desktop's commands, the terminals' notices, the desktop task, the server's
    /// reach, and the Agents panel's clock.
    fn follow_desktop(
        self: &Rc<Self>,
        commands: mpsc::Receiver<ShellCommand>,
        notices: TerminalNotices,
        desktop: tokio::task::JoinHandle<anyhow::Result<()>>,
    ) {
        spawn_command_loop(Rc::downgrade(self), commands);
        spawn_notice_loop(Rc::downgrade(self), notices);
        spawn_desktop_watch(Rc::downgrade(self), desktop);
        spawn_server_watch(Rc::downgrade(self), self.server_link.reach());
        if matches!(self.chrome, Chrome::Main(_)) {
            spawn_agents_redraw(Rc::downgrade(self));
        }
    }

    /// Presents the window itself with `token`, which the shell needs to give it focus.
    fn present_window(&self, token: Option<&ActivationToken>) {
        if let Some(token) = token {
            self.window.set_startup_id(token.as_ref());
        }
        self.window.present();
        self.launch_step(LaunchStep::Presented);
    }

    /// Moves the cursor that custom shaders read while `moving`, as a preview of a cursor or
    /// trail shader asks, without touching the shown session's cursor, input, or program.
    pub(crate) fn preview_cursor_motion(&self, moving: bool) {
        self.content.set_cursor_motion(moving);
    }

    /// `profile` is a profile's name or id.
    pub(crate) fn select_profile(&self, profile: String) {
        self.shell
            .borrow()
            .select_profile(RequestedProfile::NameOrId(profile));
    }

    pub(crate) fn open_settings(&self) {
        self.shell.borrow_mut().open_settings_when_connected();
        self.refresh();
    }

    /// Shows `session` as the Agents panel's Open does, once the desktop connected.
    pub(crate) fn open_session_when_connected(&self, session: HostSession) {
        self.shell.borrow_mut().open_session_when_connected(session);
        self.refresh();
    }

    /// Tears the shell down without reporting closes and destroys the window once every terminal
    /// retired, or after [`RETIREMENT_DURATION_MAX`].
    pub(crate) fn close(self: &Rc<Self>) {
        let started = {
            let mut shell = self.shell.borrow_mut();
            let started = !shell.is_closing();
            shell.teardown();
            started
        };
        if started {
            eprintln!("closing the window once its terminals stop");
            glib::timeout_add_local_once(
                RETIREMENT_DURATION_MAX,
                glib::clone!(
                    #[weak(rename_to = session)]
                    self,
                    move || session.retirement_deadline_passed()
                ),
            );
            self.refresh();
        }
        self.destroy_if_retired();
    }

    fn retirement_deadline_passed(&self) {
        eprintln!(
            "closing the window although some terminals did not stop within {} seconds",
            RETIREMENT_DURATION_MAX.as_secs()
        );
        self.window.destroy();
    }

    fn destroy_if_retired(&self) {
        let retired = {
            let shell = self.shell.borrow();
            shell.is_closing() && shell.retired()
        };
        if retired {
            self.window.destroy();
        }
    }

    fn install_actions(self: &Rc<Self>) {
        for action in TabAction::ALL {
            let simple = gio::SimpleAction::new(action.name(), action.parameter_type());
            simple.connect_activate(glib::clone!(
                #[weak(rename_to = session)]
                self,
                move |_, parameter| session.activate(action, parameter)
            ));
            self.window.add_action(&simple);
        }
    }

    /// The quake's new-tab button toggles its session list, which steps aside for the other
    /// actions.
    fn activate(&self, action: TabAction, parameter: Option<&glib::Variant>) {
        if action == TabAction::New && self.is_quake() {
            if !self.shell.borrow().palette_shown() {
                self.quake_command(QuakeListCommand::Toggle);
            }
            return;
        }
        let tab = parameter
            .and_then(glib::Variant::get::<u64>)
            .and_then(|id| self.shell.borrow().tabs().find_in_row(id));
        if apply_tab_action(&mut self.shell.borrow_mut(), action, tab) {
            self.close_quake_list();
            self.refresh();
        }
    }

    const fn role(&self) -> WindowRole {
        match self.chrome {
            Chrome::Main(_) => WindowRole::Main,
            Chrome::Quake(_) => WindowRole::Quake,
            Chrome::Ask(_) => WindowRole::Ask,
        }
    }

    const fn is_quake(&self) -> bool {
        matches!(self.chrome, Chrome::Quake(_))
    }

    const fn is_ask(&self) -> bool {
        matches!(self.chrome, Chrome::Ask(_))
    }

    /// Hides the Ask window while it is active, as `mimux-gui ask toggle` asks; otherwise shows
    /// the conversation for `tab`, the tab the user viewed, and presents the window with `token`.
    /// Hiding minimizes rather than unmaps, which would tear the terminal's GL area down.
    pub(crate) fn toggle_ask(&self, tab: Option<SummonTab>, token: Option<&ActivationToken>) {
        if self.window.is_active() {
            eprintln!("hiding the window on toggle");
            self.window.minimize();
            return;
        }
        self.shell.borrow().summon(tab);
        self.present_window(token);
    }

    /// Closes the quake's session list, unless the quake holds no session; redraw afterwards.
    fn close_quake_list(&self) {
        if let Chrome::Quake(quake) = &self.chrome {
            let shell = self.shell.borrow();
            quake
                .list
                .borrow_mut()
                .command(QuakeListCommand::Close, &QuakeContext::from_shell(&shell));
        }
    }

    /// Runs a quake list command and applies its effect to the shell.
    fn quake_command(&self, command: QuakeListCommand) {
        let Chrome::Quake(quake) = &self.chrome else {
            return;
        };
        let effect = {
            let shell = self.shell.borrow();
            quake
                .list
                .borrow_mut()
                .command(command, &QuakeContext::from_shell(&shell))
        };
        if let Some(effect) = effect {
            effect.apply(&mut self.shell.borrow_mut());
        }
        self.refresh();
    }

    fn connect_window(self: &Rc<Self>) {
        self.window.connect_close_request(glib::clone!(
            #[weak(rename_to = session)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_| {
                session.close();
                glib::Propagation::Stop
            }
        ));
        self.window.connect_map(glib::clone!(
            #[weak(rename_to = session)]
            self,
            move |_| session.update_visibility()
        ));
        self.window.connect_unmap(glib::clone!(
            #[weak(rename_to = session)]
            self,
            move |_| session.update_visibility()
        ));
        self.window.connect_realize(glib::clone!(
            #[weak(rename_to = session)]
            self,
            move |_| session.follow_surface()
        ));
        self.window.connect_is_active_notify(glib::clone!(
            #[weak(rename_to = session)]
            self,
            move |window| {
                session.publish_context();
                session.content.update_focus();
                session.column_changed(ColumnChange::Focus);
                // A quake hidden while its list showed comes back on its terminal.
                if !window.is_active() {
                    session.shell.borrow_mut().release_enter();
                    session.quake_command(QuakeListCommand::Close);
                }
            }
        ));
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to = session)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |controller, key, keycode, modifiers| {
                if is_control(key) {
                    session.content.set_control_held(true);
                }
                // The Resume confirmation holds the keyboard, so neither the window's bindings nor
                // the terminal or the sidebar beneath it see a key.
                if let Some(resume) = session.open_resume() {
                    return resume.hold_key(key, modifiers);
                }
                // So does a panel on the overlay layer, which takes its own keys.
                if session.layer.holds_keyboard() {
                    return glib::Propagation::Proceed;
                }
                if let Some(routed) = session.task_picker_key(controller, key, keycode, modifiers) {
                    return routed;
                }
                if key == gdk::Key::Escape
                    && is_plain(modifiers)
                    && !session.side_panel_has_focus()
                    && session.dismiss_palette()
                {
                    return glib::Propagation::Stop;
                }
                if is_enter(key) && session.press_enter(modifiers) {
                    return glib::Propagation::Stop;
                }
                // Window keybindings, such as switching tabs, also act over the palette.
                if session
                    .content
                    .window_key(controller, key, keycode, modifiers)
                {
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            }
        ));
        keys.connect_key_released(glib::clone!(
            #[weak(rename_to = session)]
            self,
            move |_, key, _, _| {
                if is_enter(key) {
                    session.shell.borrow_mut().release_enter();
                }
                if is_control(key) {
                    session.content.set_control_held(false);
                }
            }
        ));
        self.window.add_controller(keys);
    }

    /// Where a key goes while the task picker shows, which then takes every key: its own keys act
    /// before window keybindings, which claim some of them, and no key reaches the terminal
    /// beneath it. `None` while the picker is closed.
    fn task_picker_key(
        &self,
        controller: &gtk4::EventControllerKey,
        key: gdk::Key,
        keycode: u32,
        modifiers: gdk::ModifierType,
    ) -> Option<glib::Propagation> {
        let field = self.task_picker.focused_field()?;
        let routed = task_picker_key(key, modifiers, field, || {
            self.content.window_key(controller, key, keycode, modifiers)
        });
        Some(match routed {
            TaskPickerKey::Command(command) => {
                self.task_picker_command(command);
                glib::Propagation::Stop
            }
            TaskPickerKey::Field if self.task_picker.holds_keyboard() => glib::Propagation::Proceed,
            TaskPickerKey::Bound | TaskPickerKey::Field => glib::Propagation::Stop,
        })
    }

    /// Performs the shown tab's status card action, as its button would, when Enter does;
    /// returns whether the key stops at the window, as the action's Enter and its repeats do.
    fn press_enter(&self, modifiers: gdk::ModifierType) -> bool {
        let press = EnterPress {
            modified: !is_plain(modifiers),
            terminal_focused: self.content.terminal_focused(),
        };
        let outcome = self.shell.borrow_mut().press_enter(press);
        match outcome {
            EnterOutcome::Perform(id, action) => WidgetExt::activate_action(
                &self.window,
                TabAction::from(action).detailed(),
                Some(&id.get().to_variant()),
            )
            .is_ok(),
            EnterOutcome::Swallow => true,
            EnterOutcome::Pass => false,
        }
    }

    /// Minimizing changes the toplevel's state and the monitors the compositor shows the surface
    /// on, not the window's mapping.
    fn follow_surface(self: &Rc<Self>) {
        let Some(surface) = self.window.surface() else {
            return;
        };
        self.monitors.follow(&surface);
        let Ok(toplevel) = surface.downcast::<gdk::Toplevel>() else {
            return;
        };
        toplevel.connect_state_notify(glib::clone!(
            #[weak(rename_to = session)]
            self,
            move |toplevel| {
                tracing::debug!(state = ?toplevel.state(), "window toplevel state changed");
                session.update_visibility();
            }
        ));
    }

    fn monitors_changed(&self, presence: MonitorPresence) {
        tracing::debug!(?presence, "window monitor presence changed");
        self.update_visibility();
    }

    /// The shell shows no terminal while the window is hidden, as [`visibility::window_shown`]
    /// decides.
    fn update_visibility(&self) {
        let state = self
            .window
            .surface()
            .and_downcast::<gdk::Toplevel>()
            .map_or(gdk::ToplevelState::empty(), |toplevel| toplevel.state());
        let visible =
            visibility::window_shown(self.window.is_mapped(), state, self.monitors.presence());
        self.shell.borrow_mut().set_window_visible(visible);
        self.refresh();
    }

    /// Steps the shown palette back, which hides it once nothing else is left to dismiss; false
    /// while no palette shows.
    fn dismiss_palette(&self) -> bool {
        if !self.shell.borrow().palette_shown() {
            return false;
        }
        self.palette_command(PaletteCommand::Dismiss);
        true
    }

    /// Moves the keyboard as [`keyboard_target`] decides at `moment`, while the page shows a
    /// terminal when `terminal_shown` and the slot the Appearance panel when `appearance_open`.
    fn move_keyboard(&self, moment: KeyboardMoment, terminal_shown: bool, appearance_open: bool) {
        let quake_list_open = match &self.chrome {
            Chrome::Quake(quake) => quake.overlay.holds_keyboard(),
            Chrome::Main(_) | Chrome::Ask(_) => false,
        };
        let holders = KeyboardHolders {
            terminal_shown,
            open: [
                (Surface::Resume, self.resume_open()),
                (Surface::TaskPicker, self.task_picker.is_open()),
                (Surface::Palette, self.palette.is_open()),
                (Surface::QuakeList, quake_list_open),
                (Surface::Viewer, self.viewer_open()),
                (Surface::Appearance, appearance_open),
            ]
            .into_iter()
            .filter_map(|(surface, open)| open.then_some(surface))
            .collect(),
        };
        match keyboard_target(&holders, moment) {
            Some(KeyboardTarget::Terminal) => self.content.focus_terminal(),
            Some(KeyboardTarget::TaskPicker) => self.task_picker.focus(),
            Some(KeyboardTarget::Palette) => self.palette.focus(),
            Some(KeyboardTarget::QuakeList) => {
                if let Chrome::Quake(quake) = &self.chrome {
                    quake.overlay.focus();
                }
            }
            None => {}
        }
    }

    /// Moves the keyboard at `moment`, between redraws, over the page the last redraw showed.
    fn move_keyboard_between_redraws(&self, moment: KeyboardMoment) {
        let appearance_open =
            self.shell.borrow().side_panel(SidePanelSide::End) == Some(SidePanel::Appearance);
        let terminal_shown = matches!(self.page_shown.get(), Some(Page::Terminal(_)));
        self.move_keyboard(moment, terminal_shown, appearance_open);
    }

    /// Gives the keyboard back once a control let it go, as [`KeyboardMoment::Released`] decides.
    fn return_keyboard(&self) {
        self.move_keyboard_between_redraws(KeyboardMoment::Released);
    }

    /// Gives the keyboard back to the shown terminal after pasted paths reached it, unless
    /// something outside the content area, such as a panel on the overlay layer or the Agents
    /// panel, holds it.
    fn return_keyboard_after_paste(&self) {
        let content = self.content.widget().upcast_ref::<gtk4::Widget>();
        let keyboard_on_content = gtk4::prelude::RootExt::focus(&self.window)
            .is_none_or(|focus| &focus == content || focus.is_ancestor(content));
        if keyboard_on_content {
            self.move_keyboard_between_redraws(KeyboardMoment::PastedOnContent);
        }
    }

    fn lost_server_command(self: &Rc<Self>, command: LostServerCommand) {
        match command {
            LostServerCommand::RetryNow => self.retry_server(),
            LostServerCommand::StartServer => {
                self.content.show_server_start(&StartState::Starting);
                glib::spawn_future_local(start_server(Rc::downgrade(self)));
            }
        }
    }

    fn server_start_ended(&self, start: &ServerStart) {
        self.content
            .show_server_start(&StartState::Ended(start.notice()));
        if start.retries() {
            self.retry_server();
        }
    }

    /// Tries the server and every disconnected tab terminal again without waiting out backoff.
    fn retry_server(&self) {
        self.server_link.retry_now();
        self.shell.borrow().retry_terminals();
    }

    fn palette_command(&self, command: PaletteCommand) {
        self.shell.borrow_mut().palette_command(command);
        self.refresh();
    }

    fn task_picker_command(&self, command: TaskPickerCommand) {
        self.shell.borrow_mut().task_picker_command(command);
        self.refresh();
    }

    /// Follows files dragged over the terminal; returns whether the shown terminal takes them.
    fn drag(&self, event: DragEvent) -> bool {
        let accepted = {
            let mut shell = self.shell.borrow_mut();
            match event {
                DragEvent::Enter => shell.begin_drag(),
                // Hovering changes nothing the window draws.
                DragEvent::Motion => return shell.drag_accepted(),
                DragEvent::Counted(files) => shell.count_dragged_files(files),
                DragEvent::Leave => {
                    shell.end_drag();
                    false
                }
                DragEvent::Drop(files) => shell.drop_files(files),
            }
        };
        self.refresh();
        accepted
    }

    /// Asks which files to upload for `tab`, the tab the palette showed when the user asked.
    fn pick_files(&self, tab: NativeTabId) {
        let session = self
            .shell
            .borrow()
            .tabs()
            .session(tab)
            .map(|tab| tab.session().name().to_string());
        let dialog = gtk4::FileDialog::builder()
            .title(session.map_or_else(
                || "Choose files".to_owned(),
                |session| format!("Choose files for {session}"),
            ))
            .accept_label("Choose")
            .modal(true)
            .build();
        let picked = Rc::clone(&self.files_picked);
        dialog.open_multiple(Some(&self.window), gio::Cancellable::NONE, move |chosen| {
            picked(tab, chosen_paths(chosen));
        });
    }

    fn files_picked(&self, tab: NativeTabId, files: Vec<PathBuf>) {
        self.shell.borrow_mut().upload_picked(tab, files);
        self.refresh();
        self.return_keyboard();
    }

    /// Lets a finished upload's status fade after it showed for a while.
    fn expire_upload_status(&self, status: Option<&UploadStatusView>) {
        let Some(status) = status.filter(|status| status.finished()) else {
            return;
        };
        let duration = if status.state == UploadStatusState::Succeeded {
            UPLOAD_SUCCEEDED_DURATION
        } else {
            UPLOAD_FAILED_DURATION
        };
        self.upload_status_expiry.expire_after(status.id, duration);
    }

    fn clear_upload_status(&self, id: UploadBatchId) {
        self.shell.borrow_mut().clear_upload_status(id);
        self.refresh();
    }

    fn clear_tab_move_failure(&self, id: u64) {
        self.shell.borrow_mut().clear_tab_move_failure(id);
        self.refresh();
    }

    /// Shows a drop on the tab row and asks the desktop to save it.
    fn move_tabs(&self, drop: MoveDesktopTabs) {
        self.shell.borrow_mut().move_tabs(drop);
        self.refresh();
    }

    fn surface_resized(&self, pixels: SurfacePixels) {
        if let Some(Page::Terminal(id)) = self.page_shown.get() {
            let layout = self.layout(pixels);
            self.shell.borrow_mut().resize(id, layout);
        }
    }

    /// Lays out the surface with the cell and padding for its current content scale.
    fn layout(&self, pixels: SurfacePixels) -> SurfaceLayout {
        self.content.layout(pixels, gtk_content_scale(pixels.scale))
    }

    /// Redraws from the shell, lays out a newly shown surface, and applies the shell's effects.
    fn refresh(&self) {
        let (effects, view) = {
            let mut shell = self.shell.borrow_mut();
            (shell.take_effects(), self.read_view(&shell))
        };
        self.actions.profile.set_state(
            &view
                .profile_id
                .map(|id| id.to_string())
                .unwrap_or_default()
                .to_variant(),
        );
        self.publish_context();
        self.follow_launch_shell();
        let terminal_newly_shown = self.content.show(&view);
        let shown_tab = view.tabs.iter().find(|tab| tab.selected);
        self.host_edge.show(HostEdge::for_shown_tab(
            self.role(),
            shown_tab.map(|tab| &tab.key),
            &view.host_monograms,
        ));
        self.drop_card
            .show(view.drop_card.as_ref(), &view.host_monograms);
        self.expire_upload_status(view.upload_status.as_ref());
        let terminal_shown = matches!(view.page, Page::Terminal(_));
        let list_released_keyboard = self.show_chrome(&view);
        let card_closed = self.show_pickers(&view, terminal_shown) || list_released_keyboard;
        let appearance_open = view.end_panel == Some(SidePanel::Appearance);
        self.move_keyboard(
            KeyboardMoment::Redrawn {
                terminal_newly_shown,
                card_closed,
            },
            terminal_shown,
            appearance_open,
        );
        if let Some(change) = self.slot.show(view.end_panel) {
            self.side_panel_changed(change, terminal_shown, appearance_open);
        }
        if let Chrome::Main(main) = &self.chrome
            && let Some(change) = main
                .column
                .show(view.start_panel == Some(SidePanel::Agents))
        {
            self.side_panel_changed(change, terminal_shown, appearance_open);
        }
        if self.page_shown.replace(Some(view.page)) != Some(view.page)
            && let Page::Terminal(id) = view.page
            && let Some(pixels) = self.content.pixels()
        {
            let layout = self.layout(pixels);
            self.shell.borrow_mut().resize(id, layout);
        }
        for effect in effects {
            match effect {
                WindowEffect::Clipboard(id, request) => self.answer_clipboard(id, request),
                WindowEffect::ReloadConfig => self.config_reload.reload(),
                WindowEffect::PickFiles(tab) => self.pick_files(tab),
                WindowEffect::FocusTerminal => self.return_keyboard_after_paste(),
                WindowEffect::OpenInQuake(session) => self.open_in_quake(&session),
            }
        }
    }

    /// Draws the role's chrome around the terminal; returns whether its card over the stage, the
    /// quake's session list or the Resume confirmation, let the keyboard go now.
    fn show_chrome(&self, view: &WindowView) -> bool {
        match (&self.chrome, &view.chrome) {
            (Chrome::Main(main), ChromeView::Tabs(chrome)) => main.show(view, chrome),
            (Chrome::Quake(quake), ChromeView::Quake(chrome)) => quake.show(view, chrome),
            (Chrome::Ask(ask), ChromeView::Ask(chrome)) => {
                ask.show(view, chrome);
                false
            }
            // The view reads the chrome it is drawn on, so their roles always match.
            (Chrome::Main(_) | Chrome::Quake(_) | Chrome::Ask(_), _) => false,
        }
    }

    /// Shows the palette and the task picker as `view` asks; returns whether one closed and
    /// neither shows.
    fn show_pickers(&self, view: &WindowView, terminal_shown: bool) -> bool {
        let palette_closed =
            self.palette
                .show(view.palette.as_ref(), terminal_shown, &view.host_monograms);
        let task_picker_closed = self
            .task_picker
            .show(view.task_picker.as_ref(), terminal_shown);
        // The shown tab, and with it whether the terminal blurs, may have changed beneath them.
        self.refresh_card_glass();
        (palette_closed || task_picker_closed)
            && !self.palette.is_open()
            && !self.task_picker.is_open()
    }

    /// Reads what the window draws from `shell`, with what its role's chrome reads beside it.
    fn read_view(&self, shell: &WindowShell) -> WindowView {
        match &self.chrome {
            Chrome::Main(main) => WindowView::new(
                shell,
                ChromeSource::Tabs {
                    usage_choices: &main.usage_choices.borrow(),
                },
            ),
            Chrome::Quake(quake) => {
                WindowView::new(shell, ChromeSource::Quake(&quake.list.borrow()))
            }
            Chrome::Ask(_) => WindowView::new(shell, ChromeSource::Ask),
        }
    }

    /// Publishes whether the window is active and what its shown tab shows.
    fn publish_context(&self) {
        let context = SummonContext::from_shell(&self.shell.borrow(), self.window.is_active());
        self.actions.context.set_state(&context.to_variant());
    }

    /// Reads the usage account choices again and redraws an open Agents panel with them, as its
    /// elapsed times and usage foot change without a redraw of the window.
    fn refresh_agents(&self) {
        let Chrome::Main(main) = &self.chrome else {
            return;
        };
        main.usage_choices.replace(usage_display::choices());
        let panel = {
            let shell = self.shell.borrow();
            if !shell.shows_side_panel(SidePanel::Agents) {
                return;
            }
            shell.agents_panel(current_agent_time(), &main.usage_choices.borrow())
        };
        main.agents.show(&panel);
    }

    /// Shows `panel` in the slot, or hides it while it shows; false when the window does not
    /// offer it, as the quake does not offer Agents.
    fn toggle_side_panel(&self, panel: SidePanel) -> bool {
        let toggled = self.shell.borrow_mut().toggle_side_panel(panel);
        if toggled {
            self.refresh();
        }
        toggled
    }

    /// Hides `panel` while it shows.
    fn close_side_panel(&self, panel: SidePanel) {
        let shown = self.shell.borrow().shows_side_panel(panel);
        if shown {
            self.shell.borrow_mut().close_side_panel(panel);
            self.refresh();
        }
    }

    /// Follows a header toggle; matching it to the slot during redraw changes nothing.
    fn show_side_panel(&self, panel: SidePanel, open: bool) {
        if self.shell.borrow().shows_side_panel(panel) == open {
            return;
        }
        {
            let mut shell = self.shell.borrow_mut();
            if open {
                shell.open_side_panel(panel);
            } else {
                shell.close_side_panel(panel);
            }
        }
        self.refresh();
    }

    /// Whether a shown side panel holds the keyboard, so it can handle dismissal first.
    fn side_panel_has_focus(&self) -> bool {
        let sidebar_has_focus = match &self.chrome {
            Chrome::Main(main) => main.column.has_focus(),
            Chrome::Quake(_) | Chrome::Ask(_) => false,
        };
        self.slot.has_focus() || sidebar_has_focus
    }

    /// Follows the Agents column: the terminal's grid keeps beside it, laid out again only when
    /// that moved, its glass follows it at once, and focus within it keeps the shader moving.
    /// A resize that ended is remembered.
    fn column_changed(&self, change: ColumnChange) {
        let Chrome::Main(MainChrome { column, .. }) = &self.chrome else {
            return;
        };
        self.content
            .set_glass(column.glass().map(|(covered, strength)| ColumnGlass {
                column: covered,
                look: GlassLook::SMOKED,
                strength,
            }));
        self.content
            .set_focus_beside(column.has_focus() && self.window.is_active());
        self.layer.refresh_backdrop();
        self.refresh_card_glass();
        if self.content.set_start_column(column.inset()) {
            self.relayout();
        }
        if change == ColumnChange::Resized {
            let open = self.shell.borrow().shows_side_panel(SidePanel::Agents);
            self.save_window_state(open);
        }
    }

    /// Follows the top bar's height: the terminal's grid, the cards over it, the Agents column,
    /// and the side panel slot keep below the bar, laid out again only when the grid moved, and
    /// the terminal blurs its picture beneath the bar.
    fn top_bar_changed(&self, height: u32) {
        let Chrome::Main(MainChrome { column, .. }) = &self.chrome else {
            return;
        };
        column.set_top_inset(height);
        self.slot.set_top_inset(height);
        let band = BandGlass {
            height,
            look: GlassLook::SMOKED,
        };
        if self.content.set_top_band(Some(band)) {
            self.relayout();
        }
        self.layer.refresh_backdrop();
        self.refresh_card_glass();
    }

    /// Blurs the terminal beneath the overlay layer's panel while only the terminal lies beneath
    /// it, and only while the terminal blurs at all; returns whether it does, so the panel draws
    /// its tint for glass.
    fn show_panel_glass(&self, backdrop: Option<PanelBackdrop>) -> bool {
        let glass = backdrop
            .filter(|_| self.content.blurs_glass())
            .and_then(|backdrop| {
                glass_look::panel_glass(&self.layer, self.content.terminal_widget(), backdrop)
            });
        self.content.set_panel_glass(glass);
        glass.is_some()
    }

    /// Blurs the terminal beneath a card over the stage while only the terminal lies beneath it,
    /// and only while the terminal blurs at all; returns whether it does, so the card draws its
    /// tint for glass.
    fn show_card_glass(&self, glass: &StageCardGlass, backdrop: Option<CardBackdrop>) -> bool {
        let pane = backdrop
            .filter(|_| self.content.blurs_glass())
            .and_then(|backdrop| {
                glass_look::card_glass(glass, self.content.terminal_widget(), backdrop)
            });
        self.content.set_card_glass(glass.card_kind(), pane);
        pane.is_some()
    }

    /// Asks the open cards over the stage where their glass goes again.
    fn refresh_card_glass(&self) {
        if self.palette.is_open() {
            self.palette.glass().refresh();
        }
        if self.task_picker.is_open() {
            self.task_picker.glass().refresh();
        }
    }

    /// Remembers whether Agents is the open panel for the next launch, and moves the keyboard as
    /// [`KeyboardMoment::PanelChanged`] decides.
    fn side_panel_changed(&self, change: SlotChange, terminal_shown: bool, appearance_open: bool) {
        let agents = Some(SidePanel::Agents);
        if change.closed == agents || change.opened == agents {
            self.save_window_state(change.opened == agents);
        }
        let moment = KeyboardMoment::PanelChanged {
            appearance_opened: change.opened == Some(SidePanel::Appearance),
        };
        self.move_keyboard(moment, terminal_shown, appearance_open);
    }

    fn agents_command(&self, command: AgentsPanelCommand) {
        let remembered = matches!(
            command,
            AgentsPanelCommand::TogglePin(_) | AgentsPanelCommand::ToggleClosed
        );
        {
            let mut shell = self.shell.borrow_mut();
            match command {
                AgentsPanelCommand::Answer {
                    key,
                    revision,
                    answer,
                } => shell.answer_agent(&key, revision, answer),
                AgentsPanelCommand::Open(session) => shell.open_agent_session(session),
                AgentsPanelCommand::TogglePin(session) => shell.toggle_agent_pin(session),
                AgentsPanelCommand::Reveal { item, link } => shell.reveal_app_item(&item, link),
                AgentsPanelCommand::Close { key, revision } => {
                    shell.close_agent_thread(&key, revision);
                }
                AgentsPanelCommand::Reopen(key) => shell.reopen_agent_thread(&key),
                AgentsPanelCommand::AskResume(key) => shell.ask_agent_resume(&key),
                AgentsPanelCommand::ConfirmResume => shell.confirm_agent_resume(),
                AgentsPanelCommand::CancelResume => shell.cancel_agent_resume(),
                AgentsPanelCommand::ToggleClosed => {
                    shell.toggle_agent_closed_list();
                }
            }
        }
        if remembered {
            self.save_window_state(true);
        }
        self.refresh();
    }

    /// Does what an item of tab `id`'s menu asks: Show in Agents panel also scrolls to the agent's
    /// row, and pins and the Closed list it unfolds are remembered.
    fn tab_menu_command(&self, id: NativeTabId, command: TabMenuCommand) {
        let revealed = match &command {
            TabMenuCommand::ShowAgent(key) => Some(key.clone()),
            _ => None,
        };
        let remembered = matches!(
            command,
            TabMenuCommand::TogglePin(_) | TabMenuCommand::ShowAgent(_)
        );
        self.shell.borrow_mut().run_tab_menu_command(id, command);
        if remembered {
            let open = self.shell.borrow().shows_side_panel(SidePanel::Agents);
            self.save_window_state(open);
        }
        self.close_quake_list();
        self.refresh();
        if let (Some(key), Chrome::Main(main)) = (revealed, &self.chrome) {
            main.agents.reveal(&key);
        }
    }

    /// Whether the Resume confirmation shows, holding the keyboard.
    fn resume_open(&self) -> bool {
        self.open_resume().is_some()
    }

    /// The Resume confirmation, while it shows.
    fn open_resume(&self) -> Option<&ResumeModal> {
        match &self.chrome {
            Chrome::Main(main) => Some(main.resume.as_ref()).filter(|resume| resume.is_open()),
            Chrome::Quake(_) | Chrome::Ask(_) => None,
        }
    }

    /// Has the port's quake window show `session`, a resumed thread's session outside every
    /// project, starting the quake when none runs; the Agents sidebar says why when it cannot.
    fn open_in_quake(&self, session: &HostSession) {
        let display = WidgetExt::display(&self.window);
        if let Err(error) = instance::open_in_quake(self.port, session, &display) {
            eprintln!("launching the quake window to show `{session}` failed: {error:#}");
            let message = format!(
                "{} is outside every project, and the quake window couldn't show it: {error:#}",
                session.name()
            );
            self.shell.borrow_mut().quake_open_failed(message);
            self.refresh();
        }
    }

    /// Whether the file viewer shows, holding the keyboard.
    fn viewer_open(&self) -> bool {
        match &self.chrome {
            Chrome::Main(main) => main.viewer.is_open(),
            Chrome::Quake(_) | Chrome::Ask(_) => false,
        }
    }

    /// Opens a path Ctrl+clicked in `tab`, which shows `session`, in the file viewer.
    fn open_path(&self, tab: NativeTabId, session: HostSession, marked: MarkedPath) {
        if let Chrome::Main(main) = &self.chrome {
            main.viewer.open(tab, session, marked.path);
        }
    }

    /// Answers a tab terminal's clipboard request; pastes go back to that tab's terminal.
    fn answer_clipboard(&self, id: NativeTabId, request: ClipboardRequest) {
        let input = self.shell.borrow().terminal(id).map(TabTerminal::input);
        if let Some(input) = input {
            terminal_clipboard::handle(&self.window, input, request);
        }
    }

    fn handle_commands(&self, commands: impl IntoIterator<Item = ShellCommand>) {
        {
            let mut shell = self.shell.borrow_mut();
            for command in commands {
                shell.handle(command);
            }
        }
        self.refresh();
    }

    /// Applies terminal notices, which also finish a closing window once its terminals retired.
    fn handle_notices(&self, notices: impl IntoIterator<Item = TerminalNotice>) {
        {
            let mut shell = self.shell.borrow_mut();
            for notice in notices {
                shell.terminal_notice(notice);
            }
        }
        self.refresh();
        self.destroy_if_retired();
    }
}

/// Offers the Appearance panel in the slot.
fn add_appearance_panel(
    session: &Weak<SessionWindow>,
    slot: &SidePanelView,
    layer: &OverlayLayer,
    appearance: AppearanceLink,
) {
    slot.add(
        SidePanel::Appearance,
        AppearancePanelWidget::new(layer, appearance, appearance_hooks(session)),
    );
}

impl SessionWindow {
    /// Remembers for the next launch whether the Agents sidebar is open, its width, and the
    /// pinned sessions.
    fn save_window_state(&self, agents_panel_open: bool) {
        let (Some(writer), Chrome::Main(main)) = (&self.window_state, &self.chrome) else {
            return;
        };
        let shell = self.shell.borrow();
        writer.save(&SessionWindowState {
            agents_panel_open,
            agents_panel_width: Some(main.column.width()),
            pinned_agent_sessions: shell.pinned_agent_sessions().to_vec(),
            agents_closed_open: shell.agent_closed_list_open(),
        });
    }
}

/// Reopens the Agents sidebar and restores its pins as the window remembered them, and returns
/// the sidebar's remembered width.
fn restore_remembered_state(shell: &mut WindowShell, file: Option<&SessionWindowStateFile>) -> u32 {
    let remembered = remembered_state(file);
    if remembered.agents_panel_open {
        shell.open_side_panel(SidePanel::Agents);
    }
    shell.restore_agent_pins(remembered.pinned_agent_sessions);
    shell.restore_agent_closed_list(remembered.agents_closed_open);
    remembered
        .agents_panel_width
        .unwrap_or(COLUMN_WIDTH_DEFAULT_PX)
}

/// What the window remembered at its last launch; an unreadable file starts from the defaults.
fn remembered_state(file: Option<&SessionWindowStateFile>) -> SessionWindowState {
    file.map(|file| {
        file.load().unwrap_or_else(|error| {
            eprintln!("the window's remembered state was not read: {error:#}");
            SessionWindowState::default()
        })
    })
    .unwrap_or_default()
}

/// The content scale of a surface whose widget has `scale_factor`, under GTK's current font
/// resolution, which Ghostty reads again at every resize.
pub(crate) fn gtk_content_scale(scale_factor: NonZeroU32) -> ContentScale {
    surface_layout::content_scale(
        scale_factor,
        gtk4::Settings::default().map(|settings| settings.gtk_xft_dpi()),
    )
}

/// Returns whether the action applied; a tab action whose tab is gone does nothing.
fn apply_tab_action(shell: &mut WindowShell, action: TabAction, tab: Option<NativeTabId>) -> bool {
    match (action, tab) {
        (TabAction::New, _) => shell.request_new_tab_picker(),
        (TabAction::TogglePalette, _) => return shell.toggle_picker(),
        (TabAction::EditProjects, _) => match shell.status().profile_id {
            Some(profile_id) => shell.request_palette(PalettePage::Projects(profile_id)),
            None => return false,
        },
        (TabAction::Select, Some(id)) => shell.select(id),
        (TabAction::Close, Some(id)) => shell.close_by_user(id),
        (TabAction::Reopen, Some(id)) => shell.reopen(id),
        (TabAction::Retry, Some(id)) => shell.retry(id),
        (TabAction::Select | TabAction::Close | TabAction::Reopen | TabAction::Retry, None) => {
            return false;
        }
    }
    true
}

fn is_control(key: gdk::Key) -> bool {
    matches!(key, gdk::Key::Control_L | gdk::Key::Control_R)
}

/// Runs `method` on the window while it lives; once it is gone, answers `R::default()`.
fn weak_handler<A, R: Default>(
    session: &Weak<SessionWindow>,
    method: impl Fn(&SessionWindow, A) -> R + 'static,
) -> impl Fn(A) -> R + 'static {
    let session = session.clone();
    move |argument| {
        session
            .upgrade()
            .map_or_else(R::default, |session| method(&session, argument))
    }
}

fn tab_menu_hooks(session: &Weak<SessionWindow>) -> TabMenuHooks {
    let source = session.clone();
    let handler = session.clone();
    TabMenuHooks {
        source: Rc::new(move |id, kill| {
            source
                .upgrade()
                .and_then(|session| session.shell.borrow().tab_menu(id, kill))
        }),
        handler: Rc::new(move |id, command| {
            if let Some(session) = handler.upgrade() {
                session.tab_menu_command(id, command);
            }
        }),
    }
}

fn lost_server_handler(session: Weak<SessionWindow>) -> LostServerHandler {
    Rc::new(move |command| {
        if let Some(session) = session.upgrade() {
            session.lost_server_command(command);
        }
    })
}

/// The cards over the stage that stay above the status cards the content area adds per tab, and
/// above the quake's session list.
struct StageCards {
    drop_card: DropCard,
    palette: Rc<SessionPalette>,
    task_picker: Rc<TaskPickerOverlay>,
}

/// Adds the drop card, the palette, and the task picker over `stage`, in that order, the window
/// blurring the terminal beneath the palette's and the picker's cards.
fn stage_cards(session: &Weak<SessionWindow>, stage: &gtk4::Overlay) -> StageCards {
    let cards = StageCards {
        drop_card: DropCard::new(),
        palette: SessionPalette::new(Rc::new(weak_handler(
            session,
            SessionWindow::palette_command,
        ))),
        task_picker: TaskPickerOverlay::new(Rc::new(weak_handler(
            session,
            SessionWindow::task_picker_command,
        ))),
    };
    stage.add_overlay(cards.drop_card.widget());
    stage.add_overlay(cards.palette.widget());
    stage.add_overlay(cards.task_picker.widget());
    for glass in [cards.palette.glass(), cards.task_picker.glass()] {
        glass.follow_backdrop(stage, card_backdrop_handler(session.clone()));
    }
    cards
}

/// The stage that holds `content` beneath the cards and panels over the terminal, the window's
/// overlay layer, whose panels keep the pointer from the terminal and blur it beneath them, and
/// the host edge over the window's start edge.
fn stage_and_layer(
    session: &Weak<SessionWindow>,
    content: &ContentArea,
) -> (gtk4::Overlay, OverlayLayer, HostEdgeBand) {
    let stage = gtk4::Overlay::builder().child(content.widget()).build();
    let layer = OverlayLayer::new();
    layer.guard(content.terminal_widget());
    layer.follow_backdrop(panel_backdrop_handler(session.clone()));
    // Added before the chrome makes any panel, the band lies beneath the layer's panels and over
    // the whole of the window's content, its tab row included.
    let host_edge = HostEdgeBand::new();
    layer.widget().add_overlay(host_edge.widget());
    (stage, layer, host_edge)
}

/// Blurs the terminal beneath the overlay layer's panel.
fn panel_backdrop_handler(
    session: Weak<SessionWindow>,
) -> impl Fn(&OverlayLayer, Option<PanelBackdrop>) -> bool + 'static {
    move |_, backdrop| {
        session
            .upgrade()
            .is_some_and(|session| session.show_panel_glass(backdrop))
    }
}

/// Blurs the terminal beneath a card over the stage.
fn card_backdrop_handler(
    session: Weak<SessionWindow>,
) -> impl Fn(&StageCardGlass, Option<CardBackdrop>) -> bool + 'static {
    move |glass, backdrop| {
        session
            .upgrade()
            .is_some_and(|session| session.show_card_glass(glass, backdrop))
    }
}

/// Closes the Appearance panel as it asks, and moves the cursor for the shaders it previews.
fn appearance_hooks(session: &Weak<SessionWindow>) -> AppearanceHooks {
    let close = weak_handler(session, |session, ()| {
        session.close_side_panel(SidePanel::Appearance);
    });
    AppearanceHooks {
        close: Box::new(move || close(())),
        cursor_motion: Box::new(weak_handler(session, SessionWindow::preview_cursor_motion)),
    }
}

fn files_picked_handler(session: Weak<SessionWindow>) -> FilesPicked {
    Rc::new(move |tab, files| {
        if let Some(session) = session.upgrade() {
            session.files_picked(tab, files);
        }
    })
}

/// The chosen files' paths on this machine, reading one more than a pick takes, so the shell can
/// refuse too many; none when the dialog was dismissed or failed.
fn chosen_paths(chosen: Result<gio::ListModel, glib::Error>) -> Vec<PathBuf> {
    let files = match chosen {
        Ok(files) => files,
        Err(error) => {
            if !error.matches(gtk4::DialogError::Dismissed) {
                eprintln!("choosing files to upload: {error}");
            }
            return Vec::new();
        }
    };
    (0..files.n_items())
        .take(DROPPED_FILES_MAX + 1)
        .filter_map(|index| files.item(index).and_downcast::<gio::File>()?.path())
        .collect()
}

/// Applies desktop commands as they arrive, a bounded batch per redraw.
fn spawn_command_loop(session: Weak<SessionWindow>, mut commands: mpsc::Receiver<ShellCommand>) {
    glib::spawn_future_local(batches::follow_in_batches(
        async move |batch, limit| commands.recv_many(batch, limit).await,
        move |batch| {
            let Some(session) = session.upgrade() else {
                return ControlFlow::Break(());
            };
            batches::apply_unless_panicking("desktop commands", || {
                session.handle_commands(batch);
            });
            ControlFlow::Continue(())
        },
    ));
}

/// Applies terminal notices as they arrive, a bounded batch per redraw.
fn spawn_notice_loop(session: Weak<SessionWindow>, mut notices: TerminalNotices) {
    glib::spawn_future_local(batches::follow_in_batches(
        async move |batch, limit| notices.next_batch(batch, limit).await,
        move |batch| {
            let Some(session) = session.upgrade() else {
                return ControlFlow::Break(());
            };
            batches::apply_unless_panicking("terminal notices", || {
                session.handle_notices(batch);
            });
            ControlFlow::Continue(())
        },
    ));
}

/// Starts the registered service off the main thread, as `mimux up` does, and reports how that
/// ended to the panel.
async fn start_server(session: Weak<SessionWindow>) {
    let start = gio::spawn_blocking(server_start::start_service)
        .await
        .unwrap_or_else(|_| ServerStart::Failed("the start request panicked".to_owned()));
    if let Some(session) = session.upgrade() {
        session.server_start_ended(&start);
    }
}

/// Follows whether the window reaches its server.
fn spawn_server_watch(session: Weak<SessionWindow>, mut reach: watch::Receiver<ServerReach>) {
    glib::spawn_future_local(async move {
        loop {
            let current = reach.borrow_and_update().clone();
            let Some(session) = session.upgrade() else {
                return;
            };
            session.shell.borrow_mut().set_server_reach(current);
            session.refresh();
            drop(session);
            if reach.changed().await.is_err() {
                return;
            }
        }
    });
}

/// Redraws an open Agents panel's elapsed times while the window lives, and reads the usage
/// account choices again in case their file monitor missed a change.
fn spawn_agents_redraw(session: Weak<SessionWindow>) {
    glib::timeout_add_local(AGENTS_REDRAW_INTERVAL, move || {
        let Some(session) = session.upgrade() else {
            return glib::ControlFlow::Break;
        };
        session.refresh_agents();
        glib::ControlFlow::Continue
    });
}

/// Closes the window when the desktop stops before it.
fn spawn_desktop_watch(
    session: Weak<SessionWindow>,
    desktop: tokio::task::JoinHandle<anyhow::Result<()>>,
) {
    glib::spawn_future_local(async move {
        let outcome = desktop.await;
        let Some(session) = session.upgrade() else {
            return;
        };
        match outcome {
            Ok(Ok(())) if session.shell.borrow().is_closing() => return,
            Ok(Ok(())) => eprintln!("the desktop stopped while the window was open"),
            Ok(Err(error)) => eprintln!("the desktop failed: {error:#}"),
            Err(error) => eprintln!("the desktop task ended abnormally: {error}"),
        }
        session.close();
    });
}
