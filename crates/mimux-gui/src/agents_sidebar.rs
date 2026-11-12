//! Keeps the Agents sidebar running through a panic while it draws. The window's model owns what
//! the sidebar shows, so a panicked panel loses nothing but its open menus and details: this drops
//! it and draws a new one. A panel that keeps panicking stops after a few restarts and says so.
//!
//! Only a panic on the way down from a draw is caught. One inside a GTK callback, such as a signal
//! handler or a timer, cannot unwind through GTK and ends the process.

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
    time::{Duration, Instant},
};

use gtk4::prelude::*;
use mimux_gui::window_shell::agents::AgentsPanelView;
use mimux_models::agents::AgentKey;

use crate::{
    agents_panel::{AgentsPanel, AgentsPanelHandler, PANEL_WIDTH_MIN_PX},
    overlay_layer::OverlayLayer,
    side_panel_view::SlotPanel,
};

/// How many restarts [`RESTARTS_WINDOW`] allows before the sidebar stops.
pub(crate) const RESTARTS_MAX: usize = 3;
const RESTARTS_WINDOW: Duration = Duration::from_mins(5);

/// The restarts still inside [`RESTARTS_WINDOW`].
#[derive(Default)]
struct RecentRestarts {
    times: VecDeque<Instant>,
}

impl RecentRestarts {
    /// Records a restart at `now`, unless too many happened lately.
    fn allow(&mut self, now: Instant) -> bool {
        self.times
            .retain(|time| now.duration_since(*time) < RESTARTS_WINDOW);
        if self.times.len() >= RESTARTS_MAX {
            return false;
        }
        self.times.push_back(now);
        true
    }
}

pub(crate) struct AgentsSidebar {
    root: gtk4::Box,
    panel: RefCell<Rc<AgentsPanel>>,
    /// Where the panel's menus and details open.
    layer: OverlayLayer,
    handler: AgentsPanelHandler,
    restarts: RefCell<RecentRestarts>,
    stopped: Cell<bool>,
}

impl AgentsSidebar {
    pub(crate) fn new(layer: &OverlayLayer, handler: AgentsPanelHandler) -> Rc<Self> {
        let panel = AgentsPanel::new(layer, handler.clone());
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .build();
        root.append(&panel.widget());
        Rc::new(Self {
            root,
            panel: RefCell::new(panel),
            layer: layer.clone(),
            handler,
            restarts: RefCell::default(),
            stopped: Cell::default(),
        })
    }

    pub(crate) fn show(&self, view: &AgentsPanelView) {
        self.draw(view, AgentsPanel::show);
    }

    /// Scrolls to `key`'s row and lights it for a moment.
    pub(crate) fn reveal(&self, key: &AgentKey) {
        if !self.stopped.get() {
            self.panel.borrow().reveal(key);
        }
    }

    /// Draws `view` through `draw`, restarting the panel for as long as that panics and
    /// [`RecentRestarts`] allows. Calls after the sidebar stopped do nothing.
    pub(crate) fn draw(
        &self,
        view: &AgentsPanelView,
        draw: impl Fn(&Rc<AgentsPanel>, &AgentsPanelView),
    ) {
        if self.stopped.get() {
            return;
        }
        let panel = Rc::clone(&self.panel.borrow());
        let mut drawn = catch_unwind(AssertUnwindSafe(|| draw(&panel, view))).is_ok();
        while !drawn {
            if !self.restarts.borrow_mut().allow(Instant::now()) {
                self.stop();
                return;
            }
            eprintln!("the Agents sidebar panicked while drawing, so it is starting over");
            drawn = catch_unwind(AssertUnwindSafe(|| {
                let panel = self.replace_panel();
                draw(&panel, view);
            }))
            .is_ok();
        }
    }

    fn replace_panel(&self) -> Rc<AgentsPanel> {
        let next = AgentsPanel::new(&self.layer, self.handler.clone());
        let previous = self.panel.replace(Rc::clone(&next));
        previous.closing();
        self.root.remove(&previous.widget());
        self.root.append(&next.widget());
        next
    }

    /// Replaces the panel with a note, since drawing it keeps failing.
    fn stop(&self) {
        eprintln!("the Agents sidebar panicked too often, so it stopped");
        self.stopped.set(true);
        let panel = self.panel.borrow();
        panel.closing();
        self.root.remove(&panel.widget());
        let note = gtk4::Label::builder()
            .label("The Agents sidebar stopped after repeated errors. Restart mimux-gui to bring it back; its log says what failed.")
            .wrap(true)
            .xalign(0.0)
            .css_classes(["agents-empty"])
            .build();
        let failed = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .width_request(PANEL_WIDTH_MIN_PX)
            .vexpand(true)
            .css_classes(["agents-panel"])
            .build();
        failed.append(&note);
        self.root.append(&failed);
    }
}

impl SlotPanel for AgentsSidebar {
    fn widget(&self) -> gtk4::Widget {
        self.root.clone().upcast()
    }

    fn closing(&self) {
        self.panel.borrow().closing();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restarts_stop_at_the_limit() {
        let start = Instant::now();
        let mut restarts = RecentRestarts::default();
        for _ in 0..RESTARTS_MAX {
            assert!(restarts.allow(start));
        }
        assert!(!restarts.allow(start));
        assert!(!restarts.allow(start + RESTARTS_WINDOW / 2));
    }

    #[test]
    fn restarts_outside_the_window_stop_counting() {
        let start = Instant::now();
        let mut restarts = RecentRestarts::default();
        for _ in 0..RESTARTS_MAX {
            assert!(restarts.allow(start));
        }
        assert!(restarts.allow(start + RESTARTS_WINDOW));
    }
}
