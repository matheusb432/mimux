//! The content area: the window's one terminal surface, which draws the shown tab, the frame
//! around it while the tab shows its scratch, each tab's status card over it, the empty page, and
//! the panel that replaces the cards while the server is lost.
//!
//! One terminal canvas serves every tab, so the window holds a single GL context however many tabs
//! it has shown. A tab's card and cells are released once the shell stops listing the tab, which is
//! after its terminal's workers stopped.
//!
//! A column over the stage's start edge, as the Agents sidebar is, insets the terminal's grid,
//! and the cards, the empty page, and the lost-server panel center beside it; a band over its top
//! edge, as the session window's top bar is, insets them from above.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use gtk4::{gdk, glib, prelude::*};
use mimux_gui::{
    keybindings::FontSizeChange,
    session_files::SessionFiles,
    tab_terminal::AttachmentState,
    window_shell::{TabStop, tabs::NativeTabId},
};
use mimux_terminal_engine::SurfaceLayout;
use mimux_terminal_renderer::font::ContentScale;
use tokio::sync::watch;

use crate::{
    empty_page::EmptyPage,
    glass_look::{BandGlass, ColumnGlass, PanelGlass},
    lost_server_panel::{LeadingAction, LostServerHandler, LostServerPanel, StartState},
    scratch_frame,
    shader_workshop::ShaderWorkshop,
    stage_card_glass::StageCard,
    surface_layout::{StartColumn, SurfacePixels},
    surface_status::SurfaceStatus,
    terminal_canvas::TerminalCanvas,
    terminal_config::TerminalConfig,
    terminal_input::BindingWindow,
    terminal_path_hover::{self, PathOpened, TerminalPathHover},
    terminal_surface::{self, TerminalSurface},
    window_view::{Page, SurfaceView, WindowView},
};

/// Receives the terminal surface's new size.
pub(crate) type ResizeHandler = Rc<dyn Fn(SurfacePixels)>;

pub(crate) struct ContentArea {
    overlay: gtk4::Overlay,
    surface: TerminalSurface<NativeTabId>,
    /// Lies over the terminal's text and below every page and card.
    path_mark: gtk4::Box,
    /// Frames the terminal while the shown tab shows its session's scratch companion, below
    /// every page and card.
    scratch_frame: gtk4::Box,
    empty: EmptyPage,
    lost_server: Rc<LostServerPanel>,
    tabs: RefCell<HashMap<NativeTabId, TabStatus>>,
    /// The column the terminal's grid and the cards over it lie beside.
    start_column: Rc<Cell<StartColumn>>,
    /// The height of the band over the stage's top edge, in logical pixels, that the terminal's
    /// grid and the cards over it lie below.
    top_inset: Rc<Cell<u32>>,
}

impl ContentArea {
    pub(crate) fn new(
        terminal: TerminalConfig,
        on_resize: ResizeHandler,
        lost_server: LostServerHandler,
    ) -> Self {
        let surface = TerminalSurface::new(terminal);
        surface
            .widget()
            .connect_resize(move |_, pixels| on_resize(pixels));
        let empty = EmptyPage::new();
        let overlay = gtk4::Overlay::builder()
            .child(surface.widget())
            .hexpand(true)
            .vexpand(true)
            .build();
        let path_mark = terminal_path_hover::mark();
        overlay.add_overlay(&path_mark);
        let scratch_frame = scratch_frame::new();
        overlay.add_overlay(&scratch_frame);
        overlay.add_overlay(empty.widget());
        let lost_server = LostServerPanel::new(LeadingAction::RetryNow, lost_server);
        overlay.add_overlay(lost_server.widget());
        let start_column: Rc<Cell<StartColumn>> = Rc::default();
        let top_inset: Rc<Cell<u32>> = Rc::default();
        overlay.connect_get_child_position({
            let column = Rc::clone(&start_column);
            let top_inset = Rc::clone(&top_inset);
            let path_mark = path_mark.downgrade();
            move |overlay, child| {
                beside_column(overlay, child, (column.get(), top_inset.get()), &path_mark)
            }
        });
        Self {
            overlay,
            surface,
            path_mark,
            scratch_frame,
            empty,
            lost_server,
            tabs: RefCell::default(),
            start_column,
            top_inset,
        }
    }

    pub(crate) const fn widget(&self) -> &gtk4::Overlay {
        &self.overlay
    }

    /// Adds cards for new tabs, releases those the shell no longer lists, marks stopped ones, and
    /// shows the view's page and terminal. Returns whether it shows a terminal it did not show
    /// before; see [`TerminalSurface::show`].
    pub(crate) fn show(&self, view: &WindowView) -> bool {
        let listed = |id: NativeTabId| view.surfaces.iter().any(|surface| surface.id == id);
        let mut tabs = self.tabs.borrow_mut();
        tabs.retain(|id, tab| {
            let listed = listed(*id);
            if !listed {
                self.overlay.remove_overlay(tab.status.widget());
            }
            listed
        });
        self.surface.retain_tabs(listed);
        for surface in &view.surfaces {
            let tab = tabs.entry(surface.id).or_insert_with(|| self.add(surface));
            if let Some(stop) = &surface.stop {
                tab.stop(stop);
            }
            tab.status.observe_listed_away(surface.host_away.as_ref());
            tab.status
                .offer_project_here(surface.project_here.as_deref());
            tab.status.offer_wake(surface.wake.as_ref());
        }
        for (id, tab) in tabs.iter() {
            tab.status.set_shown(view.page == Page::Terminal(*id));
            tab.status.set_server_lost(view.lost_server.is_some());
        }
        let terminal_newly_shown = self.surface.show(view.terminal.as_ref());
        self.scratch_frame.set_visible(view.scratch_frame);
        self.empty.widget().set_visible(view.page == Page::Empty);
        self.lost_server.show(view.lost_server.as_ref());
        terminal_newly_shown
    }

    /// Says `explanation` over the empty page, which shows while no tab is there.
    pub(crate) fn explain_empty(&self, explanation: &str) {
        self.empty.explain(explanation);
    }

    /// Marks paths under the pointer while Ctrl is held and opens them on Ctrl+click, as the
    /// main window does.
    pub(crate) fn hover_paths(
        &self,
        files: SessionFiles,
        on_open: PathOpened,
    ) -> Rc<TerminalPathHover> {
        let hover = TerminalPathHover::new(
            self.surface.widget(),
            self.surface.cells(),
            self.path_mark.clone(),
            files,
            on_open,
        );
        self.surface.set_path_pointer(hover.clone());
        hover
    }

    /// Follows Ctrl for the path hover, whichever widget holds the keyboard.
    pub(crate) fn set_control_held(&self, held: bool) {
        self.surface.set_control_held(held);
    }

    /// Shows how the lost-server panel's Start server request stands.
    pub(crate) fn show_server_start(&self, state: &StartState) {
        self.lost_server.show_start(state);
    }

    /// The terminal surface's allocated size; `None` before its first allocation.
    pub(crate) fn pixels(&self) -> Option<SurfacePixels> {
        self.surface.pixels()
    }

    /// The layout of a terminal shown on `pixels` at `scale`.
    pub(crate) fn layout(&self, pixels: SurfacePixels, scale: ContentScale) -> SurfaceLayout {
        self.surface.layout(pixels, scale)
    }

    /// Runs `hook` once a painted frame first showed a tab's program output.
    pub(crate) fn on_first_output_painted(
        &self,
        hook: impl FnOnce(NativeTabId, std::time::Instant) + 'static,
    ) {
        self.surface.on_first_output_painted(hook);
    }

    /// When the terminal's renderer started; `None` before it did.
    pub(crate) fn renderer_start(&self) -> Option<terminal_surface::RendererStart> {
        self.surface.renderer_start()
    }

    /// Follows the window becoming active or inactive.
    pub(crate) fn update_focus(&self) {
        self.surface.update_focus();
    }

    /// Follows whether the window shows; see [`TerminalSurface::set_window_shown`].
    pub(crate) fn set_window_shown(&self, shown: bool) {
        self.surface.set_window_shown(shown);
    }

    /// Keeps the terminal's grid and the cards over it beside `column`; returns whether that
    /// changes anything, in which case the caller lays the shown terminal out again.
    pub(crate) fn set_start_column(&self, column: StartColumn) -> bool {
        if self.start_column.replace(column) != column {
            self.overlay.queue_allocate();
        }
        self.surface.set_start_column(column)
    }

    /// Keeps the terminal's grid and the cards over it below `band`, whose picture the terminal
    /// blurs, or neither; returns whether that moves the grid, in which case the caller lays the
    /// shown terminal out again.
    pub(crate) fn set_top_band(&self, band: Option<BandGlass>) -> bool {
        let top_inset = band.map_or(0, |band| band.height);
        if self.top_inset.replace(top_inset) != top_inset {
            self.overlay.queue_allocate();
        }
        self.surface.set_top_band(band)
    }

    /// The terminal's canvas, which takes no pointer input while a panel shows over it.
    pub(crate) const fn terminal_widget(&self) -> &TerminalCanvas {
        self.surface.widget()
    }

    /// Blurs the terminal beneath a panel's `glass`, or nothing.
    pub(crate) fn set_panel_glass(&self, glass: Option<PanelGlass>) {
        self.surface.set_panel_glass(glass);
    }

    /// Blurs the terminal beneath `card`'s `glass`, or nothing.
    pub(crate) fn set_card_glass(&self, card: StageCard, glass: Option<PanelGlass>) {
        self.surface.set_card_glass(card, glass);
    }

    /// Whether the terminal blurs what lies beneath glass over it.
    pub(crate) fn blurs_glass(&self) -> bool {
        self.surface.blurs_glass()
    }

    /// Blurs the terminal's custom shader picture beneath a column's `glass`, or nothing.
    pub(crate) fn set_glass(&self, glass: Option<ColumnGlass>) {
        self.surface.set_glass(glass);
    }

    /// Follows whether the keyboard is within a widget beside the terminal; see
    /// [`TerminalSurface::set_focus_beside`].
    pub(crate) fn set_focus_beside(&self, focused: bool) {
        self.surface.set_focus_beside(focused);
    }

    /// Runs the window actions of keybindings through `window`.
    pub(crate) fn set_binding_window(&self, window: Rc<dyn BindingWindow>) {
        self.surface.set_binding_window(window);
    }

    /// Runs the window actions a key binds while another widget, such as the palette, has the
    /// keyboard; returns whether one performed.
    pub(crate) fn window_key(
        &self,
        controller: &gtk4::EventControllerKey,
        keyval: gdk::Key,
        keycode: u32,
        state: gdk::ModifierType,
    ) -> bool {
        self.surface.window_key(controller, keyval, keycode, state)
    }

    /// Changes every terminal's font size; the caller lays the shown terminal out again.
    pub(crate) fn change_font_size(&self, change: FontSizeChange) -> bool {
        self.surface.change_font_size(change)
    }

    /// Draws every terminal with a reloaded configuration; the caller lays the shown terminal
    /// out again.
    pub(crate) fn apply_config(&self, config: TerminalConfig) {
        self.surface.apply_config(config);
    }

    /// Links new custom shaders in `workshop`; see [`TerminalSurface::set_shader_workshop`].
    pub(crate) fn set_shader_workshop(&self, workshop: Rc<ShaderWorkshop>) {
        self.surface.set_shader_workshop(workshop);
    }

    /// Moves the cursor custom shaders read while `moving`; see
    /// [`TerminalSurface::set_cursor_motion`].
    pub(crate) fn set_cursor_motion(&self, moving: bool) {
        self.surface.set_cursor_motion(moving);
    }

    /// Gives the keyboard to the shown terminal, as after a palette over it closes.
    pub(crate) fn focus_terminal(&self) {
        self.surface.widget().grab_focus();
    }

    /// Whether the terminal surface holds the window's keyboard.
    pub(crate) fn terminal_focused(&self) -> bool {
        self.surface.widget().has_focus()
    }

    fn add(&self, view: &SurfaceView) -> TabStatus {
        let status = SurfaceStatus::new(view.id);
        self.overlay.add_overlay(status.widget());
        let watcher = view
            .attachment
            .clone()
            .filter(|_| view.stop.is_none())
            .map(|attachment| watch_attachment(status.clone(), attachment));
        TabStatus {
            status,
            watcher,
            stopped: false,
        }
    }
}

/// Lays every card and page over the terminal beside `column` and below a band `top_inset`
/// logical pixels tall; the path mark places itself over the grid, which already lies there.
fn beside_column(
    overlay: &gtk4::Overlay,
    child: &gtk4::Widget,
    (column, top_inset): (StartColumn, u32),
    path_mark: &glib::WeakRef<gtk4::Box>,
) -> Option<gdk::Rectangle> {
    let marks_paths = path_mark
        .upgrade()
        .is_some_and(|mark| child == mark.upcast_ref::<gtk4::Widget>());
    if marks_paths || (column.width == 0 && top_inset == 0) {
        return None;
    }
    let (width, height) = (overlay.width(), overlay.height());
    let inset = i32::try_from(column.width_beside(width.unsigned_abs()))
        .unwrap_or(i32::MAX)
        .min(width);
    let top = i32::try_from(top_inset).unwrap_or(i32::MAX).min(height);
    // GTK expects a widget measured before it is allocated. The overlay's own placement
    // measures, and this one replaces it.
    child.measure(gtk4::Orientation::Horizontal, -1);
    child.measure(gtk4::Orientation::Vertical, width - inset);
    Some(gdk::Rectangle::new(inset, top, width - inset, height - top))
}

struct TabStatus {
    status: SurfaceStatus,
    /// Shows the attachment until the terminal stops.
    watcher: Option<glib::JoinHandle<()>>,
    stopped: bool,
}

impl TabStatus {
    fn stop(&mut self, stop: &TabStop) {
        if std::mem::replace(&mut self.stopped, true) {
            return;
        }
        if let Some(watcher) = self.watcher.take() {
            watcher.abort();
        }
        self.status.show_stop(stop);
    }
}

impl Drop for TabStatus {
    fn drop(&mut self) {
        if let Some(watcher) = self.watcher.take() {
            watcher.abort();
        }
    }
}

fn watch_attachment(
    status: SurfaceStatus,
    mut attachment: watch::Receiver<AttachmentState>,
) -> glib::JoinHandle<()> {
    glib::spawn_future_local(async move {
        loop {
            let state = attachment.borrow_and_update().clone();
            status.show_attachment(&state);
            if attachment.changed().await.is_err() {
                return;
            }
        }
    })
}
