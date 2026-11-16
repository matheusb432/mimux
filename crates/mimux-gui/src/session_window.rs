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

mod actions;
mod agents;
mod ask_chrome;
mod batches;
mod expiry;
mod follow;
mod key_routing;
mod keybindings;
mod keyboard;
mod launch;
mod lifecycle;
mod lost_server;
mod main_chrome;
mod quake_chrome;
mod quake_dock;
mod redraw;
mod side_panels;
mod stage;
mod uploads;
mod visibility;
mod window_state;

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use gtk4::{gdk, gio, prelude::*};
use mimux_gui::{
    quake::dock_bus::QuakeDockBus,
    server_link::ServerLink,
    session_window_state::{SessionWindowStateFile, SessionWindowStateWriter},
    window_shell::{WindowShell, uploads::UploadBatchId},
};
use mimux_models::connections::ConfiguredServerPort;
use mimux_terminal_renderer::font::ContentScale;

use self::{
    ask_chrome::{AskChrome, ask_window_size},
    expiry::Expiry,
    lost_server::lost_server_handler,
    main_chrome::{MainChrome, MainStage},
    quake_chrome::QuakeChrome,
    side_panels::add_appearance_panel,
    stage::{stage_and_layer, stage_cards},
    uploads::{FilesPicked, files_picked_handler},
    visibility::SurfaceMonitors,
    window_state::restore_remembered_state,
};
use crate::{
    backend::WindowLink,
    config_reload::ConfigReload,
    content_area::ContentArea,
    host_edge::HostEdgeBand,
    launch_timing::LaunchTiming,
    overlay_layer::OverlayLayer,
    session_palette::SessionPalette,
    side_panel_view::SidePanelView,
    style::{self, ChromeColors},
    surface_layout::{self, FramebufferScale},
    task_picker_view::TaskPickerOverlay,
    upload_feedback::{DropCard, drop_target},
    window_role::WindowRole,
    window_view::Page,
};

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
    /// Its state is the window's [`SummonContext`](mimux_gui::summon_context::SummonContext).
    pub(crate) context: gio::SimpleAction,
}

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
}

/// The content scale of a surface whose framebuffer has `scale`, under GTK's current font
/// resolution, which Ghostty reads again at every resize.
pub(crate) fn gtk_content_scale(scale: FramebufferScale) -> ContentScale {
    surface_layout::content_scale(
        scale,
        gtk4::Settings::default().map(|settings| settings.gtk_xft_dpi()),
    )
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
