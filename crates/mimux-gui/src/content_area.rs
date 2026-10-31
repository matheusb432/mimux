//! The content area: the window's one terminal surface, which draws the shown tab, each tab's
//! status card over it, the empty page, and the panel that replaces the cards while the server is
//! lost.
//!
//! One GL area serves every tab, so the window holds a single GL context however many tabs it has
//! shown. A tab's card and cells are released once the shell stops listing the tab, which is
//! after its terminal's workers stopped.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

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
    lost_server_panel::{LostServerHandler, LostServerPanel, StartState},
    surface_layout::SurfacePixels,
    surface_status::SurfaceStatus,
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
    empty: EmptyPage,
    lost_server: Rc<LostServerPanel>,
    tabs: RefCell<HashMap<NativeTabId, TabStatus>>,
}

impl ContentArea {
    pub(crate) fn new(
        terminal: TerminalConfig,
        on_resize: ResizeHandler,
        lost_server: LostServerHandler,
    ) -> Self {
        let surface = TerminalSurface::new(terminal);
        surface.widget().connect_resize(move |area, width, height| {
            if let Some(pixels) =
                terminal_surface::physical_pixels(width, height, area.scale_factor())
            {
                on_resize(pixels);
            }
        });
        let empty = EmptyPage::new();
        let overlay = gtk4::Overlay::builder()
            .child(surface.widget())
            .hexpand(true)
            .vexpand(true)
            .build();
        let path_mark = terminal_path_hover::mark();
        overlay.add_overlay(&path_mark);
        overlay.add_overlay(empty.widget());
        let lost_server = LostServerPanel::new(lost_server);
        overlay.add_overlay(lost_server.widget());
        Self {
            overlay,
            surface,
            path_mark,
            empty,
            lost_server,
            tabs: RefCell::default(),
        }
    }

    pub(crate) const fn widget(&self) -> &gtk4::Overlay {
        &self.overlay
    }

    /// Adds cards for new tabs, releases those the shell no longer lists, marks stopped ones, and
    /// shows the view's page and terminal.
    pub(crate) fn show(&self, view: &WindowView) {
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
        }
        for (id, tab) in tabs.iter() {
            tab.status.set_shown(view.page == Page::Terminal(*id));
            tab.status.set_server_lost(view.server_lost());
        }
        self.surface.show(view.terminal.as_ref());
        self.empty.widget().set_visible(view.page == Page::Empty);
        self.lost_server.show(view.lost_server.as_ref());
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

    /// Follows the window becoming active or inactive.
    pub(crate) fn update_focus(&self) {
        self.surface.update_focus();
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

    /// Gives the keyboard to the shown terminal, as after a palette over it closes.
    /// Moves the cursor custom shaders read while `moving`; see
    /// [`TerminalSurface::set_cursor_motion`].
    pub(crate) fn set_cursor_motion(&self, moving: bool) {
        self.surface.set_cursor_motion(moving);
    }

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
