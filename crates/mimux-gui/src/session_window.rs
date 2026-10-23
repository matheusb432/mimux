//! The session window: draws the [`WindowShell`] and forwards input and toolkit state to it. The
//! quake role draws the same shell without a header, tab row, or frame, under its corner chip.
//!
//! Desktop commands and terminal notices reach the shell on the GTK main thread through local
//! futures, and the window redraws from a [`WindowView`] after each batch. Closing tears the shell
//! down and keeps the window, so no surface is freed before its workers stop, until every
//! terminal retired or a deadline passed. Keys reach the window's Ghostty keybindings, which
//! [`keybindings`] performs, and the configuration reloads when its files change.

mod keybindings;

use std::{
    cell::{Cell, RefCell},
    num::NonZeroU32,
    rc::{Rc, Weak},
    time::Duration,
};

use gtk4::{gdk, gio, glib, prelude::*};
use mimux_gui::{
    quake::list::{QuakeContext, QuakeList, QuakeListCommand, QuakeListEffect},
    tab_terminal::{ClipboardRequest, TabTerminal},
    window_shell::{
        ShellCommand, TerminalNotices, WindowEffect, WindowShell,
        palette::{PaletteCommand, PalettePage},
        tabs::{NativeTabId, Selection, SessionTab},
    },
};
use mimux_models::ghostty::ActivationToken;
use mimux_terminal_engine::SurfaceLayout;
use mimux_terminal_renderer::font::ContentScale;
use tokio::sync::mpsc;

use crate::{
    backend::WindowLink,
    config_reload::ConfigReload,
    content_area::{ContentArea, ResizeHandler},
    quake_overlay::{QuakeHandler, QuakeOverlay},
    session_palette::SessionPalette,
    style::{self, TerminalBackground},
    surface_layout::{self, SurfacePixels},
    tab_actions::TabAction,
    tab_row::TabRow,
    terminal_clipboard,
    terminal_config::{ConfigSource, TerminalConfigLoad},
    window_header::WindowHeader,
    window_role::WindowRole,
    window_view::{Page, TabStep, WINDOW_TITLE, WindowView, adjacent_tab},
};

const WINDOW_WIDTH_DEFAULT: i32 = 960;
const WINDOW_HEIGHT_DEFAULT: i32 = 600;
/// The quake's size before the `quake-terminal` extension places it, as a right-docked column.
const QUAKE_WIDTH_DEFAULT: i32 = 640;
const QUAKE_HEIGHT_DEFAULT: i32 = 800;
/// Desktop commands applied before one redraw.
const COMMAND_BATCH_MAX: usize = 32;
/// Bounds how long a closing window waits for its terminals' workers.
const RETIREMENT_DURATION_MAX: Duration = Duration::from_secs(3);

/// What a window role draws around its terminal.
enum Chrome {
    /// The session window's header and tab row.
    Tabs {
        header: WindowHeader,
        tab_row: TabRow,
    },
    /// The quake's corner chip and session list, over a terminal that runs to the edges.
    Quake {
        overlay: Rc<QuakeOverlay>,
        list: RefCell<QuakeList>,
    },
}

pub(crate) struct SessionWindow {
    window: gtk4::ApplicationWindow,
    shell: RefCell<WindowShell>,
    chrome: Chrome,
    content: ContentArea,
    palette: Rc<SessionPalette>,
    /// Its state is the selected profile's id, which marks it in the profile menu.
    profile_action: gio::SimpleAction,
    page_shown: Cell<Option<Page>>,
    style: gtk4::CssProvider,
    config_reload: Rc<ConfigReload>,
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
            shell,
            notices,
            commands,
            desktop,
            terminal,
            config_files,
        } = link;
        let background = TerminalBackground::from_config(&terminal.ghostty);
        let session = Rc::new_cyclic(|session: &Weak<Self>| {
            let content_area = ContentArea::new(terminal, resize_handler(session.clone()));
            content_area.set_binding_window(Rc::new(keybindings::SessionBindings(session.clone())));
            let config_reload = ConfigReload::new(
                ConfigSource::User,
                &config_files,
                reload_handler(session.clone()),
            );
            let palette = SessionPalette::new(palette_handler(session.clone()));
            let stage = gtk4::Overlay::builder()
                .child(content_area.widget())
                .build();
            let (chrome, window) = match role {
                WindowRole::Main => {
                    let header = WindowHeader::new(format!("app.{}", profile_action.name()));
                    let tab_row = TabRow::new();
                    let content = libadwaita::ToolbarView::new();
                    content.add_top_bar(header.widget());
                    content.add_top_bar(tab_row.widget());
                    content.set_content(Some(&stage));
                    let window = libadwaita::ApplicationWindow::builder()
                        .application(application)
                        .title(WINDOW_TITLE)
                        .default_width(WINDOW_WIDTH_DEFAULT)
                        .default_height(WINDOW_HEIGHT_DEFAULT)
                        .content(&content)
                        .build();
                    (Chrome::Tabs { header, tab_row }, window.upcast())
                }
                WindowRole::Quake => {
                    let overlay = QuakeOverlay::new(quake_handler(session.clone()));
                    stage.add_overlay(overlay.widget());
                    // No title bar, frame, rounded corners, or shadow: the extension docks the
                    // bare terminal. A libadwaita window would draw its client-side frame anyway.
                    let window = gtk4::ApplicationWindow::builder()
                        .application(application)
                        .title(role.launcher_name())
                        .decorated(false)
                        .default_width(QUAKE_WIDTH_DEFAULT)
                        .default_height(QUAKE_HEIGHT_DEFAULT)
                        .child(&stage)
                        .build();
                    let list = RefCell::new(QuakeList::default());
                    (Chrome::Quake { overlay, list }, window)
                }
            };
            // The palette stays above the status cards the content area adds per tab, and above
            // the quake's chrome.
            stage.add_overlay(palette.widget());
            let style = style::load(&WidgetExt::display(&window), background);
            style::show_window_background(&window, background);
            Self {
                window,
                shell: RefCell::new(shell),
                chrome,
                content: content_area,
                palette,
                profile_action,
                page_shown: Cell::new(None),
                style,
                config_reload,
            }
        });
        session.install_actions();
        session.connect_window();
        spawn_command_loop(Rc::downgrade(&session), commands);
        spawn_notice_loop(Rc::downgrade(&session), notices);
        spawn_desktop_watch(Rc::downgrade(&session), desktop);
        session.refresh();
        session
    }

    pub(crate) fn present(&self, token: Option<&ActivationToken>) {
        if let Some(token) = token {
            self.window.set_startup_id(token.as_ref());
        }
        self.window.present();
    }

    /// `profile` is a profile's name or id.
    pub(crate) fn select_profile(&self, profile: String) {
        self.shell.borrow().select_profile(profile);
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

    fn activate(&self, action: TabAction, parameter: Option<&glib::Variant>) {
        let tab = parameter
            .and_then(glib::Variant::get::<u64>)
            .and_then(|id| self.shell.borrow().tabs().find(id));
        if apply_tab_action(&mut self.shell.borrow_mut(), action, tab) {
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
                if key == gdk::Key::Escape && is_plain(modifiers) && session.dismiss_palette() {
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
        self.window.add_controller(keys);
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

    fn palette_command(&self, command: PaletteCommand) {
        self.shell.borrow_mut().palette_command(command);
        self.refresh();
    }

    fn surface_resized(&self, pixels: SurfacePixels) {
        if let Some(Page::Session(id)) = self.page_shown.get() {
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
        let terminal_shown = matches!(view.page, Page::Session(_));
        let list_released_keyboard = match &self.chrome {
            Chrome::Tabs { header, tab_row } => {
                header.show(&view);
                tab_row.show(&view.tabs);
                false
            }
            Chrome::Quake { overlay, list } => {
                let quake = list
                    .borrow()
                    .view(&QuakeContext::from_shell(&self.shell.borrow()));
                overlay.show(&quake, view.palette.is_none())
            }
        };
        let palette_closed = self.palette.show(view.palette.as_ref(), terminal_shown);
        if (palette_closed || list_released_keyboard) && terminal_shown {
            self.content.focus_terminal();
        }
        if self.page_shown.replace(Some(view.page)) != Some(view.page)
            && let Page::Session(id) = view.page
            && let Some(pixels) = self.content.pixels()
        {
            let layout = self.layout(pixels);
            self.shell.borrow_mut().resize(id, layout);
        }
        for effect in effects {
            match effect {
                WindowEffect::Present(token) => self.present(token.as_ref()),
                WindowEffect::Clipboard(id, request) => self.answer_clipboard(id, request),
            }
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
        Selection::Picker(_) => shell.dismiss_picker(),
        Selection::Nothing => {}
    }
}

fn select_adjacent(shell: &mut WindowShell, step: TabStep) {
    let tabs = shell.tabs();
    let ids: Vec<_> = tabs.sessions().iter().map(SessionTab::id).collect();
    let current = match tabs.selection() {
        Selection::Session(tab) => Some(tab.id()),
        Selection::Picker(_) | Selection::Nothing => None,
    };
    if let Some(id) = adjacent_tab(&ids, current, step) {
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
            session.handle_commands(command, &mut commands);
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
