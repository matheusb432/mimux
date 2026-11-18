//! The main window's path marks, after the MUX-0294 Cell highlight pick: while Ctrl is held, the
//! path under the pointer that the shown session's machine confirms gets a soft blue box over
//! its cells and the hand pointer, and Ctrl+click opens it, and Ctrl+right-click its folder,
//! instead of reaching the terminal.
//! [`PathHover`] owns the decisions; this widget waits a moment before asking, so sweeping the
//! pointer across output asks only where it rests.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
    time::Duration,
};

use gtk4::{glib, prelude::*};
use mimux_gui::{
    path_hover::{HoverChange, MarkedPath, PathClick, PathHover, PathQuery},
    session_files::SessionFiles,
    window_shell::tabs::NativeTabId,
};
use mimux_models::HostSession;
use mimux_terminal_engine::SurfacePoint;

use crate::{
    terminal_canvas::TerminalCanvas, terminal_input::PathPointer, terminal_surface::SurfaceCells,
};

/// How long the pointer rests on a token before its machine is asked about it.
const HOVER_REST_DURATION: Duration = Duration::from_millis(60);
const MARKED_CURSOR: &str = "pointer";
/// The terminal's own pointer shape, which [`crate::terminal_input`] sets.
const TERMINAL_CURSOR: &str = "text";

/// Receives a path clicked with Ctrl held in `tab`, which shows `session`, and what the click asks.
pub(crate) type PathOpened = Rc<dyn Fn(NativeTabId, HostSession, MarkedPath, PathClick)>;

pub(crate) struct TerminalPathHover {
    this: Weak<Self>,
    area: glib::WeakRef<TerminalCanvas>,
    cells: SurfaceCells<NativeTabId>,
    mark: gtk4::Box,
    files: SessionFiles,
    /// The shown tab and its session, while it offers paths.
    session: RefCell<Option<(NativeTabId, HostSession)>>,
    state: RefCell<PathHover>,
    resting: RefCell<Option<glib::SourceId>>,
    resolving: RefCell<Option<glib::JoinHandle<()>>>,
    on_open: PathOpened,
}

impl TerminalPathHover {
    /// `mark`, from [`mark`], lies over `area`.
    pub(crate) fn new(
        area: &TerminalCanvas,
        cells: SurfaceCells<NativeTabId>,
        mark: gtk4::Box,
        files: SessionFiles,
        on_open: PathOpened,
    ) -> Rc<Self> {
        Rc::new_cyclic(|this| Self {
            this: this.clone(),
            area: area.downgrade(),
            cells,
            mark,
            files,
            session: RefCell::default(),
            state: RefCell::default(),
            resting: RefCell::default(),
            resolving: RefCell::default(),
            on_open,
        })
    }

    /// Offers the paths of `session`, which `tab` shows, or none; another tab drops the mark.
    pub(crate) fn set_session(&self, session: Option<(NativeTabId, HostSession)>) {
        if *self.session.borrow() == session {
            return;
        }
        self.session.replace(session);
        self.state.borrow_mut().point(None);
        self.unmark();
    }

    fn unmark(&self) {
        if let Some(resting) = self.resting.take() {
            resting.remove();
        }
        if let Some(resolving) = self.resolving.take() {
            resolving.abort();
        }
        if self.mark.is_visible() {
            self.mark.set_visible(false);
            if let Some(area) = self.area.upgrade() {
                area.set_cursor_from_name(Some(TERMINAL_CURSOR));
            }
        }
    }

    fn rest(&self, query: PathQuery) {
        let this = self.this.clone();
        let resting = glib::timeout_add_local_once(HOVER_REST_DURATION, move || {
            if let Some(hover) = this.upgrade() {
                hover.resting.take();
                hover.resolve(query);
            }
        });
        self.resting.replace(Some(resting));
    }

    fn resolve(&self, query: PathQuery) {
        let Some((_, session)) = self.session.borrow().clone() else {
            return;
        };
        if !self.state.borrow().is_pending(query.id) {
            return;
        }
        let resolve = self
            .files
            .resolve_path(&session, query.row_cells, query.cell);
        let this = self.this.clone();
        let id = query.id;
        self.resolving
            .replace(Some(glib::spawn_future_local(async move {
                let path = resolve.await.unwrap_or_else(|error| {
                    tracing::debug!(%error, "resolving a terminal path failed");
                    None
                });
                let Some(hover) = this.upgrade() else {
                    return;
                };
                let marked = hover.state.borrow_mut().resolved(id, path).cloned();
                if let Some(marked) = marked {
                    hover.show_mark(&marked);
                }
            })));
    }

    fn show_mark(&self, marked: &MarkedPath) {
        let Some(bounds) = self.cells.bounds(marked.row, marked.path.columns.clone()) else {
            return;
        };
        // Resizing the mark while hidden would leave it at its previous size once shown.
        self.mark.set_visible(true);
        self.mark.set_margin_start(bounds.x());
        self.mark.set_margin_top(bounds.y());
        self.mark.set_size_request(bounds.width(), bounds.height());
        if let Some(area) = self.area.upgrade() {
            area.set_cursor_from_name(Some(MARKED_CURSOR));
        }
    }
}

/// The box a marked path's cells show under, which never takes the pointer from the terminal.
pub(crate) fn mark() -> gtk4::Box {
    gtk4::Box::builder()
        .halign(gtk4::Align::Start)
        .valign(gtk4::Align::Start)
        .can_target(false)
        .visible(false)
        .css_classes(["terminal-path-mark"])
        .build()
}

impl PathPointer for TerminalPathHover {
    fn hover(&self, position: Option<SurfacePoint>) {
        let pointed = position
            .filter(|_| self.session.borrow().is_some())
            .and_then(|position| self.cells.pointed_cell(position));
        let change = self.state.borrow_mut().point(pointed);
        match change {
            HoverChange::Unchanged => {}
            HoverChange::Hide => self.unmark(),
            HoverChange::Resolve(query) => {
                self.unmark();
                self.rest(query);
            }
        }
    }

    fn click(&self, position: SurfacePoint, click: PathClick) -> bool {
        let Some(pointed) = self.cells.pointed_cell(position) else {
            return false;
        };
        let Some(marked) = self.state.borrow().clicked(&pointed).cloned() else {
            return false;
        };
        let Some((tab, session)) = self.session.borrow().clone() else {
            return false;
        };
        self.state.borrow_mut().point(None);
        self.unmark();
        (self.on_open)(tab, session, marked, click);
        true
    }
}

impl Drop for TerminalPathHover {
    fn drop(&mut self) {
        self.unmark();
    }
}
