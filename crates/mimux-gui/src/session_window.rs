//! The session window: draws the [`WindowShell`] and forwards input and toolkit state to it.
//! Every role draws the same shell in the frame its [`WindowCapabilities`] lay out, with the
//! shell's side panel in a [slot](SidePanelView) beside the terminal: the session window's header
//! and tab row in a [band](crate::top_bar) over the terminal's top edge, with glass over its
//! picture ([`top_bar_frame`]); the quake's tab row along its bottom edge, without a header or
//! frame ([`bottom_tabs_frame`]); or the Ask window's one conversation under a row naming it
//! ([`conversation_frame`]). The features a window offers build beside its frame, each in its
//! module: the Agents sidebar in a [column](crate::agents_column::AgentsColumn) over the
//! terminal's start edge ([`agents_chrome`]), [`path_peeks`], the quake's
//! [`session_list`], and its needs-you [`agents_inbox`].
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
mod agents_chrome;
mod agents_inbox;
mod batches;
mod bottom_tabs_frame;
mod branches;
mod catalog_editor;
mod chrome_preview;
mod conversation_frame;
mod expiry;
mod follow;
mod key_routing;
mod keybindings;
mod keyboard;
mod launch;
mod lifecycle;
mod lost_server;
mod path_peeks;
mod quake_dock;
mod redraw;
mod session_list;
mod shell_absence;
mod side_panels;
mod stage;
#[cfg(test)]
mod tests;
mod top_bar_frame;
mod uploads;
mod visibility;
mod window_state;

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use gtk4::{gdk, gio, glib, prelude::*};
use mimux_gui::{
    keybindings::Keybindings,
    quake::dock_bus::QuakeDockBus,
    server_link::ServerLink,
    session_files::SessionFiles,
    session_window_state::{SessionWindowStateFile, SessionWindowStateWriter},
    window_capabilities::{WindowCapabilities, WindowLayout},
    window_shell::{WindowShell, uploads::UploadBatchId},
};
use mimux_models::{connections::ConfiguredServerPort, ghostty::config::GhosttyConfig};
use mimux_terminal_renderer::font::ContentScale;

pub(crate) use self::chrome_preview::ChromePreview;
use self::{
    agents_chrome::AgentsChrome,
    bottom_tabs_frame::BottomTabsFrame,
    branches::add_branches_panel,
    conversation_frame::{ConversationFrame, ask_window_size},
    expiry::Expiry,
    lost_server::lost_server_handler,
    path_peeks::PathPeeks,
    session_list::SessionList,
    shell_absence::ShellAbsence,
    side_panels::add_appearance_panel,
    stage::{stage_and_layer, stage_cards},
    top_bar_frame::TopBarFrame,
    uploads::{FilesPicked, files_picked_handler},
    visibility::SurfaceMonitors,
    window_state::restore_remembered_state,
};
use crate::{
    agents_column::AgentsColumn,
    agents_inbox_sheet::InboxSheet,
    appearance_panel_widget::ShaderStrip,
    backend::WindowLink,
    branches_panel::BranchesPanel,
    catalog_editor_view::CatalogEditorOverlay,
    config_reload::ConfigReload,
    content_area::ContentArea,
    glass_light::{self, GlassLight},
    host_edge::HostEdgeBand,
    launch_timing::LaunchTiming,
    overlay_layer::OverlayLayer,
    session_palette::SessionPalette,
    shader_pictures::ShaderPictures,
    shader_workshop::ShaderWorkshop,
    side_panel_view::SidePanelView,
    style::{self, ChromeColors},
    surface_layout::{self, FramebufferScale},
    task_picker_view::TaskPickerOverlay,
    terminal_config::{ConfigSource, TerminalConfig},
    upload_feedback::{DropCard, drop_target},
    window_role::WindowRole,
    window_view::{FrameView, Page, WindowView},
};

/// What a window draws around its terminal, as its [`WindowLayout`] lays it out.
enum Frame {
    TopBar(TopBarFrame),
    BottomTabs(BottomTabsFrame),
    ConversationHeader(ConversationFrame),
}

impl Frame {
    /// The frame `capabilities` lay out over `parts`, its window, and the side panel slot.
    fn new(
        capabilities: WindowCapabilities,
        session: &Weak<SessionWindow>,
        application: &libadwaita::Application,
        profile_action: &gio::SimpleAction,
        parts: WindowParts<'_>,
        ask_size: (i32, i32),
    ) -> (Self, gtk4::ApplicationWindow, SidePanelView) {
        let WindowParts {
            stage,
            layer,
            content,
        } = parts;
        match capabilities.layout {
            WindowLayout::TopBar => {
                let (frame, window, slot) =
                    TopBarFrame::new(session, application, profile_action, stage, layer);
                (Self::TopBar(frame), window, slot)
            }
            WindowLayout::BottomTabs => {
                let (frame, window, slot) = BottomTabsFrame::new(
                    session,
                    application,
                    stage,
                    content,
                    layer,
                    capabilities.agents_inbox,
                );
                (Self::BottomTabs(frame), window, slot)
            }
            WindowLayout::ConversationHeader => {
                let (frame, window, slot) =
                    ConversationFrame::new(application, stage, content, layer, ask_size);
                (Self::ConversationHeader(frame), window, slot)
            }
        }
    }
}

impl Frame {
    /// Keeps the stage's overlays below the top bar's band: an Agents `column` starts below the
    /// band as its height changes, and the overlays that no placement claims, such as the cards,
    /// lie below it. The other frames leave them where the stage puts them.
    fn keep_stage_below(&self, stage: &gtk4::Overlay, column: Option<&Rc<AgentsColumn>>) {
        if let Self::TopBar(frame) = self {
            if let Some(column) = column {
                frame.keep_column_below(column);
            }
            frame.keep_overlays_below(stage);
        }
    }

    /// The top bar's height in logical pixels; 0 for the frames without one.
    fn top_bar_height(&self) -> u32 {
        match self {
            Self::TopBar(frame) => frame.band_height(),
            Self::BottomTabs(_) | Self::ConversationHeader(_) => 0,
        }
    }

    /// Names the keys `keybindings` bind to the top bar's buttons in their tooltips.
    fn show_shortcuts(&self, keybindings: &Keybindings) {
        if let Self::TopBar(frame) = self {
            frame.show_shortcuts(keybindings);
        }
    }

    /// Draws the frame as `view` says.
    fn show(&self, view: &WindowView) {
        match (self, &view.frame) {
            (Self::TopBar(frame), FrameView::TopBar(drawn)) => frame.show(view, drawn),
            (Self::BottomTabs(frame), FrameView::BottomTabs(drawn)) => frame.show(view, drawn),
            (Self::ConversationHeader(frame), FrameView::ConversationHeader(drawn)) => {
                frame.show(view, drawn);
            }
            // The view reads the layout of the frame it is drawn on, so they always match.
            (Self::TopBar(_) | Self::BottomTabs(_) | Self::ConversationHeader(_), _) => {}
        }
    }
}

/// What the window's frame builds from beside the stage.
#[derive(Clone, Copy)]
struct FrameInputs<'a> {
    application: &'a libadwaita::Application,
    profile_action: &'a gio::SimpleAction,
    ask_size: (i32, i32),
}

/// A window's frame, its window and side panel slot, and the features it offers over the stage.
struct Chrome {
    frame: Frame,
    window: gtk4::ApplicationWindow,
    slot: SidePanelView,
    /// The Branches panel in the slot; absent when the window offers no Agents panel.
    branches: Option<Rc<BranchesPanel>>,
    features: Features,
}

impl Chrome {
    /// Builds the frame `capabilities` lay out, then their features over `parts`' stage, then
    /// keeps the Agents column and the stage's remaining overlays below the frame's band. GTK asks
    /// the stage's placements in the order they connected and takes the first that claims an
    /// overlay, so the band's, which claims every overlay, connects after those that claim their
    /// own, such as the Agents column's.
    fn new(
        capabilities: WindowCapabilities,
        session: &Weak<SessionWindow>,
        inputs: FrameInputs<'_>,
        parts: WindowParts<'_>,
        column_width: u32,
        files: SessionFiles,
    ) -> Self {
        let (frame, window, slot) = Frame::new(
            capabilities,
            session,
            inputs.application,
            inputs.profile_action,
            parts,
            inputs.ask_size,
        );
        let features = Features::new(capabilities, session, parts, column_width, files);
        let column = features.agents.as_ref().map(|agents| &agents.column);
        frame.keep_stage_below(parts.stage, column);
        let branches = capabilities
            .agents_panel
            .then(|| add_branches_panel(session, &slot, parts.layer));
        Self {
            frame,
            window,
            slot,
            branches,
            features,
        }
    }
}

/// Where the window's frame and features build: the stage that holds the terminal, the overlay
/// layer over the whole window, and the content area.
#[derive(Clone, Copy)]
struct WindowParts<'a> {
    stage: &'a gtk4::Overlay,
    layer: &'a OverlayLayer,
    content: &'a ContentArea,
}

/// The features a window offers beside its frame.
struct Features {
    agents: Option<AgentsChrome>,
    session_list: Option<SessionList>,
    paths: Option<PathPeeks>,
    inbox: Option<Rc<InboxSheet>>,
}

impl Features {
    /// Builds what `capabilities` offer over the stage, each over those added before it: the
    /// Agents column over the terminal's cards, then the session list, the needs-you sheet, the
    /// file viewer, and the Resume confirmation, all below the drop card and the pickers added
    /// after them.
    fn new(
        capabilities: WindowCapabilities,
        session: &Weak<SessionWindow>,
        parts: WindowParts<'_>,
        column_width: u32,
        files: SessionFiles,
    ) -> Self {
        let WindowParts {
            stage,
            layer,
            content,
        } = parts;
        let agents = capabilities
            .agents_panel
            .then(|| AgentsChrome::new(session, stage, layer, column_width));
        let session_list = capabilities
            .session_list
            .then(|| SessionList::new(session, stage));
        let inbox = capabilities
            .agents_inbox
            .then(|| agents_inbox::inbox_sheet(session, stage));
        let paths = capabilities
            .path_peeks
            .then(|| PathPeeks::new(session, stage, content, files));
        if let Some(agents) = &agents {
            agents.add_resume(stage);
        }
        Self {
            agents,
            session_list,
            paths,
            inbox,
        }
    }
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
    /// The strip over the stage where the Appearance panel chooses shaders.
    shader_strip: Rc<ShaderStrip>,
    /// The shaders' pictures, drawn in the window's font and colors.
    shader_pictures: Rc<ShaderPictures>,
    /// Shows menus and details over the whole window.
    layer: OverlayLayer,
    host_edge: HostEdgeBand,
    shell: RefCell<WindowShell>,
    /// Whether the compositor shows the window on a monitor, which the toplevel state can miss.
    monitors: Rc<SurfaceMonitors<gdk::Monitor>>,
    role: WindowRole,
    capabilities: WindowCapabilities,
    frame: Frame,
    /// Absent when the window offers no Agents panel.
    agents: Option<AgentsChrome>,
    /// The Branches panel in the slot; absent when the window offers no Agents panel.
    branches: Option<Rc<BranchesPanel>>,
    /// Absent when the window offers no path peeks.
    paths: Option<PathPeeks>,
    /// Absent when the window offers no session list.
    session_list: Option<SessionList>,
    /// The needs-you sheet; absent when the window offers no inbox.
    inbox: Option<Rc<InboxSheet>>,
    /// Holds the terminal beneath the cards over it.
    stage: gtk4::Overlay,
    content: ContentArea,
    slot: SidePanelView,
    palette: Rc<SessionPalette>,
    /// Shows the session window's task picker; other windows never open it.
    task_picker: Rc<TaskPickerOverlay>,
    catalog_editor: Rc<CatalogEditorOverlay>,
    drop_card: DropCard,
    files_picked: FilesPicked,
    /// Clears a finished upload's status once it has shown long enough.
    upload_status_expiry: Expiry<UploadBatchId>,
    actions: WindowActions,
    server_link: ServerLink,
    page_shown: Cell<Option<Page>>,
    style: style::Stylesheet,
    config_reload: Rc<ConfigReload>,
    /// Where the window remembers whether its Agents panel is open; absent without one.
    window_state: Option<SessionWindowStateWriter>,
    /// The server's port, whose quake window shows resumed sessions outside every project.
    port: ConfiguredServerPort,
    /// The launch's timing, until the window reports it.
    launch: RefCell<Option<LaunchTiming>>,
    /// The quake's dock in the GNOME Shell extension; other windows have none.
    quake_bus: RefCell<Option<Rc<QuakeDockBus>>>,
    /// What the quake or the Ask window says it lacks while Mimux Shell does not answer it.
    shell_absence: ShellAbsence,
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
            config,
            server_link,
            window_state,
            appearance,
            files,
            port,
        } = link;
        let capabilities = role.capabilities();
        let column_width = restore_remembered_state(&mut shell, window_state.as_ref());
        let colors = ChromeColors::from_config(&terminal.ghostty);
        let (shader_workshop, shader_pictures) = shader_parts(&config.source, &terminal.ghostty);
        let ask_size = ask_window_size(&terminal);
        let keybindings = terminal.keybindings.clone();
        let session = Rc::new_cyclic(|session: &Weak<Self>| {
            let content_area = Self::content_area(session, terminal, shader_workshop);
            let config_reload =
                ConfigReload::new(config, weak_handler(session, Self::apply_config));
            let (stage, layer, host_edge) = stage_and_layer(session, &content_area);
            let parts = WindowParts {
                stage: &stage,
                layer: &layer,
                content: &content_area,
            };
            let inputs = FrameInputs {
                application,
                profile_action: &actions.profile,
                ask_size,
            };
            let Chrome {
                frame,
                window,
                slot,
                branches,
                features:
                    Features {
                        agents,
                        session_list,
                        paths,
                        inbox,
                    },
            } = Chrome::new(capabilities, session, inputs, parts, column_width, files);
            let cards = stage_cards(session, &stage, &layer);
            let shaders = (Rc::clone(&cards.shader_strip), Rc::clone(&shader_pictures));
            add_appearance_panel(session, &slot, &layer, appearance, shaders);
            let style = style::load(&WidgetExt::display(&window), colors);
            glass_light::load(&WidgetExt::display(&window), GlassLight::WINDOW);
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
                role,
                capabilities,
                frame,
                agents,
                branches,
                paths,
                session_list,
                inbox,
                stage,
                content: content_area,
                slot,
                palette: cards.palette,
                task_picker: cards.task_picker,
                catalog_editor: cards.catalog_editor,
                shader_strip: cards.shader_strip,
                shader_pictures: Rc::clone(&shader_pictures),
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
                shell_absence: ShellAbsence::new(),
            }
        });
        session.frame.show_shortcuts(&keybindings);
        session.install_actions();
        session.connect_window();
        session.follow_launch();
        session.follow_desktop(commands, notices, desktop);
        session.refresh();
        session
    }

    /// The terminal's area, which draws `terminal` with `shader_workshop`'s shaders and takes
    /// the window's key bindings and dropped files.
    fn content_area(
        session: &Weak<Self>,
        terminal: TerminalConfig,
        shader_workshop: Rc<ShaderWorkshop>,
    ) -> ContentArea {
        let content_area = ContentArea::new(
            terminal,
            Rc::new(weak_handler(session, Self::surface_resized)),
            lost_server_handler(session.clone()),
        );
        content_area.set_binding_window(Rc::new(keybindings::SessionBindings(session.clone())));
        content_area.set_shader_workshop(shader_workshop);
        content_area
            .widget()
            .add_controller(drop_target(Rc::new(weak_handler(session, Self::drag))));
        content_area
    }

    const fn role(&self) -> WindowRole {
        self.role
    }
}

/// The window's shader workshop, for a configuration from `source`, and the shaders' pictures in
/// `config`'s font and colors.
fn shader_parts(
    source: &ConfigSource,
    config: &GhosttyConfig,
) -> (Rc<ShaderWorkshop>, Rc<ShaderPictures>) {
    let workshop = Rc::new(ShaderWorkshop::new(source));
    let pictures = ShaderPictures::new(Rc::clone(&workshop));
    pictures.set_style(config);
    (workshop, pictures)
}

/// The content scale of a surface whose framebuffer has `scale`, under GTK's current font
/// resolution, which Ghostty reads again at every resize.
pub(crate) fn gtk_content_scale(scale: FramebufferScale) -> ContentScale {
    surface_layout::content_scale(
        scale,
        gtk4::Settings::default().map(|settings| settings.gtk_xft_dpi()),
    )
}

/// Returns the keyboard after a control lets it go, once GTK has finished closing that control.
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
