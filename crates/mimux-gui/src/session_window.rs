//! The session window: draws the [`WindowShell`] and forwards input and toolkit state to it. The
//! quake role draws the same shell without a header or frame, with the tab row along its bottom
//! edge and its session list over the terminal. Both show the shell's side panel in a
//! [slot](SidePanelView) beside the terminal.
//!
//! Desktop commands and terminal notices reach the shell on the GTK main thread through local
//! futures, and the window redraws from a [`WindowView`] after each batch. Closing tears the shell
//! down and keeps the window, so no surface is freed before its workers stop, until every
//! terminal retired or a deadline passed. Keys reach the window's Ghostty keybindings, which
//! [`keybindings`] performs, once Enter had the chance to perform the action of the shown tab's
//! status card; the configuration reloads when its files change. Files dragged
//! over the terminal, or chosen in the file dialog the palette opens, reach the shell, which
//! decides where they go.

mod keybindings;

use std::{
    cell::{Cell, RefCell},
    num::NonZeroU32,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    rc::{Rc, Weak},
    time::Duration,
};

use gtk4::{gdk, gio, glib, prelude::*};
use mimux_client::local_server::{pet_state::PetStateDirectory, usage_display};
use mimux_gui::{
    path_hover::MarkedPath,
    quake::list::{QuakeContext, QuakeList, QuakeListCommand, QuakeListEffect},
    server_link::{ServerLink, ServerReach},
    session_files::SessionFiles,
    session_window_state::{SessionWindowState, SessionWindowStateFile},
    tab_terminal::{ClipboardRequest, TabTerminal},
    window_shell::{
        ShellCommand, TerminalNotices, WindowEffect, WindowShell,
        agents::current_agent_time,
        palette::{PaletteCommand, PalettePage},
        side_panel::{SidePanel, SidePanelSide},
        status_card::{EnterOutcome, EnterPress},
        tabs::{NativeTabId, Selection},
        uploads::{DROPPED_FILES_MAX, UploadBatchId, UploadStatusState, UploadStatusView},
    },
};
use mimux_models::{HostSession, ghostty::ActivationToken};
use mimux_terminal_engine::SurfaceLayout;
use mimux_terminal_renderer::font::ContentScale;
use tokio::sync::{mpsc, watch};

use crate::{
    agents_panel::{AgentsPanelCommand, AgentsPanelHandler},
    agents_sidebar::AgentsSidebar,
    appearance_panel_widget::{AppearanceHooks, AppearancePanelWidget},
    backend::WindowLink,
    config_reload::ConfigReload,
    content_area::{ContentArea, ResizeHandler},
    file_viewer_card::FileViewerCard,
    lost_server_panel::{LostServerCommand, LostServerHandler, StartState},
    quake_overlay::{QuakeHandler, QuakeOverlay},
    server_start::{self, ServerStart},
    session_palette::SessionPalette,
    side_panel_view::{SidePanelView, SlotChange},
    style::{self, TerminalBackground},
    surface_layout::{self, SurfacePixels},
    tab_actions::TabAction,
    tab_row::TabRow,
    terminal_clipboard,
    terminal_config::TerminalConfigLoad,
    terminal_path_hover::{PathOpened, TerminalPathHover},
    upload_feedback::{DragEvent, DragHandler, DropCard, drop_target},
    window_header::WindowHeader,
    window_role::WindowRole,
    window_view::{Page, TabStep, WINDOW_TITLE, WindowView, adjacent_tab},
};

const WINDOW_WIDTH_DEFAULT: i32 = 960;
const WINDOW_HEIGHT_DEFAULT: i32 = 600;
const TERMINAL_WIDTH_MIN_PX: i32 = 320;
/// The quake's size before the `quake-terminal` extension places it, as a right-docked column.
const QUAKE_WIDTH_DEFAULT: i32 = 640;
/// The quake is narrow, so its terminal yields more of its width to the side panel.
const QUAKE_TERMINAL_WIDTH_MIN_PX: i32 = 200;
const QUAKE_HEIGHT_DEFAULT: i32 = 800;
/// Desktop commands applied before one redraw.
const COMMAND_BATCH_MAX: usize = 32;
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
    /// The session window's header and tab row, and its Agents sidebar below them.
    Tabs {
        header: WindowHeader,
        tab_row: TabRow,
        sidebar: SidePanelView,
        agents: Rc<AgentsSidebar>,
        /// Marks paths under the pointer while Ctrl is held and opens them in `viewer`.
        paths: Rc<TerminalPathHover>,
        viewer: Rc<FileViewerCard>,
    },
    /// The quake's tab row below a terminal that runs to the other edges, and its session list
    /// over that terminal.
    Quake {
        tab_row: TabRow,
        overlay: Rc<QuakeOverlay>,
        list: RefCell<QuakeList>,
    },
}

/// Receives the files chosen for a tab in the file dialog; none when the dialog was dismissed.
type FilesPicked = Rc<dyn Fn(NativeTabId, Vec<PathBuf>)>;

pub(crate) struct SessionWindow {
    window: gtk4::ApplicationWindow,
    shell: RefCell<WindowShell>,
    chrome: Chrome,
    content: ContentArea,
    slot: SidePanelView,
    palette: Rc<SessionPalette>,
    drop_card: DropCard,
    files_picked: FilesPicked,
    /// Clears a finished upload's status once it has shown long enough.
    upload_status_expired: Rc<dyn Fn(UploadBatchId)>,
    /// The finished upload status whose expiry is scheduled.
    upload_status_expiring: Cell<Option<UploadBatchId>>,
    /// Its state is the selected profile's id.
    profile_action: gio::SimpleAction,
    server_link: ServerLink,
    page_shown: Cell<Option<Page>>,
    style: gtk4::CssProvider,
    config_reload: Rc<ConfigReload>,
    /// Where the window remembers whether its Agents panel is open; the quake has none.
    window_state: Option<SessionWindowStateFile>,
    /// Redraws the Agents panel when the saved usage account choices change; the quake has no
    /// Agents panel.
    _usage_choices_monitor: Option<gio::FileMonitor>,
}

impl SessionWindow {
    /// `profile_action` is the application's stateful action that selects a profile by name or id.
    pub(crate) fn new(
        application: &libadwaita::Application,
        role: WindowRole,
        link: WindowLink,
        profile_action: gio::SimpleAction,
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
        } = link;
        let remembered = remembered_state(window_state.as_ref());
        if remembered.agents_panel_open {
            shell.open_side_panel(SidePanel::Agents);
        }
        shell.restore_agent_pins(remembered.pinned_agent_sessions);
        let background = TerminalBackground::from_config(&terminal.ghostty);
        let session = Rc::new_cyclic(|session: &Weak<Self>| {
            let content_area = ContentArea::new(
                terminal,
                resize_handler(session.clone()),
                lost_server_handler(session.clone()),
            );
            content_area.set_binding_window(Rc::new(keybindings::SessionBindings(session.clone())));
            let config_reload = ConfigReload::new(
                config_source,
                &config_files,
                reload_handler(session.clone()),
            );
            let palette = SessionPalette::new(palette_handler(session.clone()));
            content_area
                .widget()
                .add_controller(drop_target(drag_handler(session.clone())));
            let stage = gtk4::Overlay::builder()
                .child(content_area.widget())
                .build();
            let (chrome, window, slot) = match role {
                WindowRole::Main => {
                    stage.set_width_request(TERMINAL_WIDTH_MIN_PX);
                    let slot = SidePanelView::new(&stage, SidePanelSide::End, WINDOW_WIDTH_DEFAULT);
                    let (chrome, window) = main_chrome(
                        session,
                        application,
                        &profile_action,
                        MainStage {
                            slot: &slot,
                            stage: &stage,
                            content: &content_area,
                        },
                        files,
                    );
                    (chrome, window, slot)
                }
                WindowRole::Quake => quake_chrome(session, application, &stage),
            };
            slot.add(
                SidePanel::Appearance,
                AppearancePanelWidget::new(appearance, appearance_hooks(session.clone())),
            );
            // The drop card and the palette stay above the status cards the content area adds per
            // tab, and above the quake's session list.
            let drop_card = DropCard::new();
            stage.add_overlay(drop_card.widget());
            stage.add_overlay(palette.widget());
            let usage_choices_monitor = match role {
                WindowRole::Main => watch_usage_display_choices(session.clone()),
                WindowRole::Quake => None,
            };
            let style = style::load(&WidgetExt::display(&window), background);
            style::show_window_background(&window, background);
            Self {
                window,
                shell: RefCell::new(shell),
                chrome,
                content: content_area,
                slot,
                palette,
                drop_card,
                files_picked: files_picked_handler(session.clone()),
                upload_status_expired: upload_status_expiry_handler(session.clone()),
                upload_status_expiring: Cell::new(None),
                profile_action,
                server_link: server_link.clone(),
                page_shown: Cell::new(None),
                style,
                config_reload,
                window_state,
                _usage_choices_monitor: usage_choices_monitor,
            }
        });
        session.install_actions();
        session.connect_window();
        spawn_command_loop(Rc::downgrade(&session), commands);
        spawn_notice_loop(Rc::downgrade(&session), notices);
        spawn_desktop_watch(Rc::downgrade(&session), desktop);
        spawn_server_watch(Rc::downgrade(&session), server_link.reach());
        spawn_agents_redraw(Rc::downgrade(&session));
        session.refresh();
        session
    }

    pub(crate) fn present(&self, token: Option<&ActivationToken>) {
        if let Some(token) = token {
            self.window.set_startup_id(token.as_ref());
        }
        self.window.present();
    }

    /// Moves the cursor that custom shaders read while `moving`, as a preview of a cursor or
    /// trail shader asks, without touching the shown session's cursor, input, or program.
    pub(crate) fn preview_cursor_motion(&self, moving: bool) {
        self.content.set_cursor_motion(moving);
    }

    /// `profile` is a profile's name or id.
    pub(crate) fn select_profile(&self, profile: String) {
        self.shell.borrow().select_profile(profile);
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

    const fn is_quake(&self) -> bool {
        matches!(self.chrome, Chrome::Quake { .. })
    }

    /// Closes the quake's session list, unless the quake holds no session; redraw afterwards.
    fn close_quake_list(&self) {
        if let Chrome::Quake { list, .. } = &self.chrome {
            let shell = self.shell.borrow();
            list.borrow_mut()
                .command(QuakeListCommand::Close, &QuakeContext::from_shell(&shell));
        }
    }

    /// Runs a quake list command and applies its effect to the shell.
    fn quake_command(&self, command: QuakeListCommand) {
        let Chrome::Quake { list, .. } = &self.chrome else {
            return;
        };
        let effect = {
            let shell = self.shell.borrow();
            list.borrow_mut()
                .command(command, &QuakeContext::from_shell(&shell))
        };
        if let Some(effect) = effect {
            let mut shell = self.shell.borrow_mut();
            match effect {
                QuakeListEffect::SelectTab(id) => shell.select(id),
                QuakeListEffect::CloseTab(id) => shell.close_by_user(id),
                QuakeListEffect::Attach(session) => shell.open_session(session),
                QuakeListEffect::Start(host) => shell.start_scratch(host),
                QuakeListEffect::OpenPicker => shell.request_picker(),
            }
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
            move |_| session.follow_toplevel_state()
        ));
        self.window.connect_is_active_notify(glib::clone!(
            #[weak(rename_to = session)]
            self,
            move |window| {
                session.content.update_focus();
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

    /// Minimizing and suspending change the toplevel's state, not its mapping.
    fn follow_toplevel_state(self: &Rc<Self>) {
        let Some(toplevel) = self.window.surface().and_downcast::<gdk::Toplevel>() else {
            return;
        };
        toplevel.connect_state_notify(glib::clone!(
            #[weak(rename_to = session)]
            self,
            move |_| session.update_visibility()
        ));
    }

    /// The shell shows no terminal while the window is unmapped, minimized, or suspended.
    fn update_visibility(&self) {
        let hidden = self
            .window
            .surface()
            .and_downcast::<gdk::Toplevel>()
            .is_some_and(|toplevel| {
                toplevel
                    .state()
                    .intersects(gdk::ToplevelState::MINIMIZED | gdk::ToplevelState::SUSPENDED)
            });
        let visible = self.window.is_mapped() && !hidden;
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

    /// Gives the keyboard back to the shown terminal unless the palette or the quake's session
    /// list holds it.
    fn return_keyboard(&self) {
        let list_open = match &self.chrome {
            Chrome::Quake { overlay, .. } => overlay.holds_keyboard(),
            Chrome::Tabs { .. } => false,
        };
        if !self.palette.is_open()
            && !list_open
            && !self.viewer_open()
            && self.shell.borrow().side_panel(SidePanelSide::End) != Some(SidePanel::Appearance)
            && matches!(self.page_shown.get(), Some(Page::Terminal(_)))
        {
            self.content.focus_terminal();
        }
    }

    /// Gives the keyboard back to the shown terminal after pasted paths reached it, unless
    /// something outside the terminal, such as a header popover or the Agents panel, holds it.
    fn return_keyboard_after_paste(&self) {
        let content = self.content.widget().upcast_ref::<gtk4::Widget>();
        let keyboard_on_content = gtk4::prelude::RootExt::focus(&self.window)
            .is_none_or(|focus| &focus == content || focus.is_ancestor(content));
        if keyboard_on_content {
            self.return_keyboard();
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
        if self.upload_status_expiring.replace(Some(status.id)) == Some(status.id) {
            return;
        }
        let duration = if status.state == UploadStatusState::Succeeded {
            UPLOAD_SUCCEEDED_DURATION
        } else {
            UPLOAD_FAILED_DURATION
        };
        let expired = Rc::clone(&self.upload_status_expired);
        let id = status.id;
        glib::timeout_add_local_once(duration, move || expired(id));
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
        let effects = self.shell.borrow_mut().take_effects();
        let view = WindowView::new(&self.shell.borrow());
        self.profile_action.set_state(
            &view
                .profile_id
                .map(|id| id.to_string())
                .unwrap_or_default()
                .to_variant(),
        );
        self.content.show(&view);
        self.drop_card
            .show(view.drop_card.as_ref(), &view.host_monograms);
        self.expire_upload_status(view.upload_status.as_ref());
        let terminal_shown = matches!(view.page, Page::Terminal(_));
        let list_released_keyboard = match &self.chrome {
            Chrome::Tabs {
                header,
                tab_row,
                agents,
                paths,
                viewer,
                ..
            } => {
                header.show(&view);
                tab_row.show(&view.tabs, &view.host_monograms);
                tab_row.show_upload(view.upload_status.as_ref());
                let shell = self.shell.borrow();
                let open = view.start_panel == Some(SidePanel::Agents);
                header.show_agents(shell.agents_needing_owner(), open);
                let shown = shown_session(&shell);
                viewer.follow_tab(shown.as_ref().map(|(tab, _)| *tab));
                paths.set_session(shown);
                if open {
                    let usage_choices = usage_display::choices();
                    let panel = shell.agents_panel(current_agent_time(), &usage_choices);
                    agents.show(&panel);
                }
                false
            }
            Chrome::Quake {
                tab_row,
                overlay,
                list,
            } => {
                tab_row.show(&view.tabs, &view.host_monograms);
                tab_row.show_upload(view.upload_status.as_ref());
                let shell = self.shell.borrow();
                tab_row.show_notice(&shell.status().message);
                let quake = list.borrow().view(&QuakeContext::from_shell(&shell));
                overlay.show(quake.as_ref(), view.palette.is_none(), &view.host_monograms)
            }
        };
        let palette_closed =
            self.palette
                .show(view.palette.as_ref(), terminal_shown, &view.host_monograms);
        if (palette_closed || list_released_keyboard)
            && terminal_shown
            && !self.viewer_open()
            && view.end_panel != Some(SidePanel::Appearance)
        {
            self.content.focus_terminal();
        }
        if let Some(change) = self.slot.show(view.end_panel) {
            self.side_panel_changed(change, terminal_shown);
        }
        if let Chrome::Tabs { sidebar, .. } = &self.chrome
            && let Some(change) = sidebar.show(view.start_panel)
        {
            self.side_panel_changed(change, terminal_shown);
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
            }
        }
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
            Chrome::Tabs { sidebar, .. } => sidebar.has_focus(),
            Chrome::Quake { .. } => false,
        };
        self.slot.has_focus() || sidebar_has_focus
    }

    /// Remembers whether Agents is the open panel for the next launch, and gives the keyboard
    /// back to the shown terminal unless an editor panel, which takes it, opened.
    fn side_panel_changed(&self, change: SlotChange, terminal_shown: bool) {
        let agents = Some(SidePanel::Agents);
        if change.closed == agents || change.opened == agents {
            self.save_window_state(change.opened == agents);
        }
        if change.opened != Some(SidePanel::Appearance) {
            if self.palette.is_open() {
                self.palette.focus();
            } else if terminal_shown && !self.viewer_open() {
                self.content.focus_terminal();
            }
        }
    }

    fn agents_command(&self, command: AgentsPanelCommand) {
        let pins_changed = matches!(command, AgentsPanelCommand::TogglePin(_));
        {
            let mut shell = self.shell.borrow_mut();
            match command {
                AgentsPanelCommand::Answer {
                    key,
                    revision,
                    answer,
                } => shell.answer_agent(&key, revision, answer),
                AgentsPanelCommand::Open(session) => shell.open_agent_session(session),
                AgentsPanelCommand::ShowTask(id) => shell.show_agent_task(id),
                AgentsPanelCommand::CloseTask => shell.close_agent_task(),
                AgentsPanelCommand::TogglePin(session) => shell.toggle_agent_pin(session),
                AgentsPanelCommand::Reveal { item, link } => shell.reveal_app_item(&item, link),
            }
        }
        if pins_changed {
            self.save_window_state(true);
        }
        self.refresh();
    }

    /// Whether the file viewer shows, holding the keyboard.
    fn viewer_open(&self) -> bool {
        match &self.chrome {
            Chrome::Tabs { viewer, .. } => viewer.is_open(),
            Chrome::Quake { .. } => false,
        }
    }

    /// Opens a path Ctrl+clicked in `tab`, which shows `session`, in the file viewer.
    fn open_path(&self, tab: NativeTabId, session: HostSession, marked: MarkedPath) {
        if let Chrome::Tabs { viewer, .. } = &self.chrome {
            viewer.open(tab, session, marked.path);
        }
    }

    /// Answers a tab terminal's clipboard request; pastes go back to that tab's terminal.
    fn answer_clipboard(&self, id: NativeTabId, request: ClipboardRequest) {
        let input = self.shell.borrow().terminal(id).map(TabTerminal::input);
        if let Some(input) = input {
            terminal_clipboard::handle(&self.window, input, request);
        }
    }

    fn handle_commands(&self, first: ShellCommand, commands: &mut mpsc::Receiver<ShellCommand>) {
        {
            let mut shell = self.shell.borrow_mut();
            shell.handle(first);
            for command in
                std::iter::from_fn(|| commands.try_recv().ok()).take(COMMAND_BATCH_MAX - 1)
            {
                shell.handle(command);
            }
        }
        self.refresh();
    }
}

/// Where the main window's terminal shows: its stage beside the side panel slot, and the content
/// area within the stage.
#[derive(Clone, Copy)]
struct MainStage<'a> {
    slot: &'a SidePanelView,
    stage: &'a gtk4::Overlay,
    content: &'a ContentArea,
}

/// The session window's header and tab row across its full width, above the Agents sidebar at
/// its start and the terminal stage with its side panel slot; toggling either panel leaves the
/// header and tabs in place. Paths Ctrl+clicked in the terminal open in a file viewer over the
/// stage.
fn main_chrome(
    session: &Weak<SessionWindow>,
    application: &libadwaita::Application,
    profile_action: &gio::SimpleAction,
    stage: MainStage<'_>,
    files: SessionFiles,
) -> (Chrome, gtk4::ApplicationWindow) {
    let MainStage {
        slot,
        stage,
        content: content_area,
    } = stage;
    let header = WindowHeader::new(
        format!("app.{}", profile_action.name()),
        profile_selector_handler(session.clone()),
        keyboard_return_handler(session.clone()),
        agents_toggle_handler(session.clone()),
    );
    let tab_row = TabRow::new();
    let agents = AgentsSidebar::new(agents_handler(session.clone()));
    let viewer = FileViewerCard::new(
        files.clone(),
        Rc::new(keyboard_return_handler(session.clone())),
    );
    stage.add_overlay(viewer.widget());
    let paths = content_area.hover_paths(files, path_open_handler(session.clone()));
    let sidebar = SidePanelView::new(slot.widget(), SidePanelSide::Start, WINDOW_WIDTH_DEFAULT);
    sidebar.add(SidePanel::Agents, agents.clone());
    let content = libadwaita::ToolbarView::new();
    content.add_top_bar(header.widget());
    content.add_top_bar(tab_row.widget());
    content.set_content(Some(sidebar.widget()));
    let window = libadwaita::ApplicationWindow::builder()
        .application(application)
        .title(WINDOW_TITLE)
        .default_width(WINDOW_WIDTH_DEFAULT)
        .default_height(WINDOW_HEIGHT_DEFAULT)
        .content(&content)
        .build();
    let chrome = Chrome::Tabs {
        header,
        tab_row,
        sidebar,
        agents,
        paths,
        viewer,
    };
    (chrome, window.upcast())
}

fn quake_chrome(
    session: &Weak<SessionWindow>,
    application: &libadwaita::Application,
    stage: &gtk4::Overlay,
) -> (Chrome, gtk4::ApplicationWindow, SidePanelView) {
    let overlay = QuakeOverlay::new(quake_handler(session.clone()));
    stage.add_overlay(overlay.widget());
    stage.set_width_request(QUAKE_TERMINAL_WIDTH_MIN_PX);
    let slot = SidePanelView::new(stage, SidePanelSide::End, QUAKE_WIDTH_DEFAULT);
    let tab_row = TabRow::new();
    tab_row.widget().add_css_class("bottom");
    let content = libadwaita::ToolbarView::new();
    content.set_content(Some(slot.widget()));
    content.add_bottom_bar(tab_row.widget());
    // No title bar, frame, rounded corners, or shadow: the extension docks the
    // bare terminal. A libadwaita window would draw its client-side frame anyway.
    let window = gtk4::ApplicationWindow::builder()
        .application(application)
        .title(WindowRole::Quake.launcher_name())
        .decorated(false)
        .default_width(QUAKE_WIDTH_DEFAULT)
        .default_height(QUAKE_HEIGHT_DEFAULT)
        .child(&content)
        .build();
    let list = RefCell::new(QuakeList::default());
    let chrome = Chrome::Quake {
        tab_row,
        overlay,
        list,
    };
    (chrome, window, slot)
}

/// The shown tab and the session it shows, whose paths the window offers.
fn shown_session(shell: &WindowShell) -> Option<(NativeTabId, HostSession)> {
    let id = shell.tabs().shown_in_row()?;
    shell
        .terminal(id)
        .and(shell.tabs().session(id))
        .map(|tab| (id, tab.session().clone()))
}

impl SessionWindow {
    /// Remembers for the next launch whether the Agents sidebar is open, and the pinned sessions.
    fn save_window_state(&self, agents_panel_open: bool) {
        let Some(file) = &self.window_state else {
            return;
        };
        let state = SessionWindowState {
            agents_panel_open,
            pinned_agent_sessions: self.shell.borrow().pinned_agent_sessions().to_vec(),
        };
        if let Err(error) = file.save(&state) {
            eprintln!("the Agents sidebar's state was not saved: {error:#}");
        }
    }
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
        (TabAction::New, _) => shell.request_picker(),
        (TabAction::EditProjects, _) => match shell.status().profile_id {
            Some(profile_id) => shell.request_palette(PalettePage::Projects(profile_id)),
            None => return false,
        },
        (TabAction::CloseSelected, _) => close_selected(shell),
        (TabAction::Previous, _) => select_adjacent(shell, TabStep::Previous),
        (TabAction::Next, _) => select_adjacent(shell, TabStep::Next),
        (TabAction::Select, Some(id)) => shell.select(id),
        (TabAction::Close, Some(id)) => shell.close_by_user(id),
        (TabAction::Reopen, Some(id)) => shell.reopen(id),
        (TabAction::Retry, Some(id)) => shell
            .terminal(id)
            .into_iter()
            .for_each(TabTerminal::retry_now),
        (TabAction::Select | TabAction::Close | TabAction::Reopen | TabAction::Retry, None) => {
            return false;
        }
    }
    true
}

fn is_control(key: gdk::Key) -> bool {
    matches!(key, gdk::Key::Control_L | gdk::Key::Control_R)
}

fn is_enter(key: gdk::Key) -> bool {
    matches!(
        key,
        gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter
    )
}

fn is_plain(modifiers: gdk::ModifierType) -> bool {
    !modifiers.intersects(
        gdk::ModifierType::CONTROL_MASK
            | gdk::ModifierType::SHIFT_MASK
            | gdk::ModifierType::ALT_MASK
            | gdk::ModifierType::SUPER_MASK,
    )
}

fn quake_handler(session: Weak<SessionWindow>) -> QuakeHandler {
    Rc::new(move |command| {
        if let Some(session) = session.upgrade() {
            session.quake_command(command);
        }
    })
}

fn lost_server_handler(session: Weak<SessionWindow>) -> LostServerHandler {
    Rc::new(move |command| {
        if let Some(session) = session.upgrade() {
            session.lost_server_command(command);
        }
    })
}

/// Asks the desktop for the profile selector's summaries as it opens.
fn profile_selector_handler(session: Weak<SessionWindow>) -> impl Fn() + 'static {
    move || {
        if let Some(session) = session.upgrade() {
            session.shell.borrow().summarize_profiles();
        }
    }
}

/// Returns the keyboard after a header control lets it go, once GTK has finished closing that
/// control.
fn keyboard_return_handler(session: Weak<SessionWindow>) -> impl Fn() + 'static {
    move || {
        let session = session.clone();
        glib::idle_add_local_once(move || {
            if let Some(session) = session.upgrade() {
                session.return_keyboard();
            }
        });
    }
}

/// Runs the panel's commands; opening a session gives the keyboard back to the terminal, even when
/// that session already showed, so typing reaches the agent.
fn agents_handler(session: Weak<SessionWindow>) -> AgentsPanelHandler {
    let return_keyboard = keyboard_return_handler(session.clone());
    Rc::new(move |command| {
        let opens = matches!(command, AgentsPanelCommand::Open(_));
        if let Some(session) = session.upgrade() {
            session.agents_command(command);
        }
        if opens {
            return_keyboard();
        }
    })
}

fn agents_toggle_handler(session: Weak<SessionWindow>) -> impl Fn(bool) + 'static {
    move |open| {
        if let Some(session) = session.upgrade() {
            session.show_side_panel(SidePanel::Agents, open);
        }
    }
}

fn path_open_handler(session: Weak<SessionWindow>) -> PathOpened {
    Rc::new(move |tab, host_session, marked| {
        if let Some(session) = session.upgrade() {
            session.open_path(tab, host_session, marked);
        }
    })
}

/// Closes the Appearance panel as it asks, and moves the cursor for the shaders it previews.
fn appearance_hooks(session: Weak<SessionWindow>) -> AppearanceHooks {
    let moving = session.clone();
    AppearanceHooks {
        close: Box::new(move || {
            if let Some(session) = session.upgrade() {
                session.close_side_panel(SidePanel::Appearance);
            }
        }),
        cursor_motion: Box::new(move |motion| {
            if let Some(session) = moving.upgrade() {
                session.preview_cursor_motion(motion);
            }
        }),
    }
}

fn drag_handler(session: Weak<SessionWindow>) -> DragHandler {
    Rc::new(move |event| session.upgrade().is_some_and(|session| session.drag(event)))
}

fn files_picked_handler(session: Weak<SessionWindow>) -> FilesPicked {
    Rc::new(move |tab, files| {
        if let Some(session) = session.upgrade() {
            session.files_picked(tab, files);
        }
    })
}

fn upload_status_expiry_handler(session: Weak<SessionWindow>) -> Rc<dyn Fn(UploadBatchId)> {
    Rc::new(move |id| {
        if let Some(session) = session.upgrade() {
            session.shell.borrow_mut().clear_upload_status(id);
            session.refresh();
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

fn palette_handler(session: Weak<SessionWindow>) -> crate::session_palette::PaletteHandler {
    Rc::new(move |command| {
        if let Some(session) = session.upgrade() {
            session.palette_command(command);
        }
    })
}

/// Applies each reloaded configuration while the window lives.
fn reload_handler(session: Weak<SessionWindow>) -> impl Fn(TerminalConfigLoad) + 'static {
    move |load| {
        if let Some(session) = session.upgrade() {
            session.apply_config(load);
        }
    }
}

fn resize_handler(session: Weak<SessionWindow>) -> ResizeHandler {
    Rc::new(move |pixels| {
        if let Some(session) = session.upgrade() {
            session.surface_resized(pixels);
        }
    })
}

fn close_selected(shell: &mut WindowShell) {
    match shell.tabs().selection() {
        Selection::Session(tab) => {
            let id = tab.id();
            shell.close_by_user(id);
        }
        Selection::Settings(id) => shell.close_by_user(id),
        Selection::Picker(_) => shell.dismiss_picker(),
        Selection::Nothing => {}
    }
}

fn select_adjacent(shell: &mut WindowShell, step: TabStep) {
    let tabs = shell.tabs();
    if let Some(id) = adjacent_tab(&tabs.row(), tabs.selected_in_row(), step) {
        shell.select(id);
    }
}

/// Applies desktop commands as they arrive, a bounded batch per redraw.
fn spawn_command_loop(session: Weak<SessionWindow>, mut commands: mpsc::Receiver<ShellCommand>) {
    glib::spawn_future_local(async move {
        while let Some(command) = commands.recv().await {
            let Some(session) = session.upgrade() else {
                return;
            };
            // A panic would otherwise end this loop, and every update the window gets with it.
            let handled = catch_unwind(AssertUnwindSafe(|| {
                session.handle_commands(command, &mut commands);
            }));
            if handled.is_err() {
                eprintln!("applying a desktop command panicked; the window keeps following it");
            }
        }
    });
}

/// Applies terminal notices, which also finish a closing window once its terminals retired.
fn spawn_notice_loop(session: Weak<SessionWindow>, mut notices: TerminalNotices) {
    glib::spawn_future_local(async move {
        while let Some(notice) = notices.next().await {
            let Some(session) = session.upgrade() else {
                return;
            };
            session.shell.borrow_mut().terminal_notice(notice);
            session.refresh();
            session.destroy_if_retired();
        }
    });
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

/// Redraws an open Agents panel's elapsed times while the window lives.
fn spawn_agents_redraw(session: Weak<SessionWindow>) {
    glib::timeout_add_local(AGENTS_REDRAW_INTERVAL, move || {
        let Some(session) = session.upgrade() else {
            return glib::ControlFlow::Break;
        };
        let agents_shown = session.shell.borrow().shows_side_panel(SidePanel::Agents);
        if agents_shown {
            session.refresh();
        }
        glib::ControlFlow::Continue
    });
}

/// Redraws an open Agents panel once the settings picker or the pet saves usage display choices,
/// without waiting for its periodic redraw or a new usage sample.
fn watch_usage_display_choices(session: Weak<SessionWindow>) -> Option<gio::FileMonitor> {
    let state = PetStateDirectory::from_environment()?;
    let file = gio::File::for_path(usage_display::saved_path(&state));
    let monitor = file
        .monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
        .inspect_err(|error| {
            eprintln!(
                "the Agents panel takes up usage account choices only on its periodic redraw: \
                 {error}"
            );
        })
        .ok()?;
    monitor.connect_changed(move |_, _, _, _| {
        let Some(session) = session.upgrade() else {
            return;
        };
        let agents_shown = session.shell.borrow().shows_side_panel(SidePanel::Agents);
        if agents_shown {
            session.refresh();
        }
    });
    Some(monitor)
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
