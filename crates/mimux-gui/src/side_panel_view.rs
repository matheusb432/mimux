//! A side panel slot beside its content, as the slot at the window's end beside the terminal
//! stage; the Agents sidebar at its start is a [column over the stage](crate::agents_column)
//! instead. A slot has one divider whose width every panel in it shares, and at most one panel
//! showing, as the shell's [`SidePanelSlot`] decides. With no panel the slot hides and its content
//! takes its width.
//!
//! The slot's width changes once as it opens and once as it closes, never during [motion], since
//! each change resizes the terminal and its multiplexer window: a panel opening the empty slot
//! slides in from its edge as it fades in, the last one closing slides back out before the slot
//! collapses, and a panel replacing another crossfades with it in place.
//!
//! A panel joins the slot with [`SidePanelView::add`]; the window then shows it by opening its
//! [`SidePanel`] in the shell.
//!
//! [`SidePanelSlot`]: mimux_gui::window_shell::side_panel::SidePanelSlot
//! [motion]: crate::motion

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gtk4::prelude::*;
use mimux_gui::window_shell::side_panel::{SidePanel, SidePanelSide};

use crate::motion::Motion;

/// The slot's width when a panel first opens.
pub(crate) const SLOT_WIDTH_DEFAULT_PX: i32 = 400;

/// A panel the slot shows.
pub(crate) trait SlotPanel {
    /// The panel's root, which the slot shows and hides.
    fn widget(&self) -> gtk4::Widget;

    /// Runs once the slot shows the panel.
    fn opened(&self) {}

    /// Runs as the slot starts hiding the panel, which keeps showing while it leaves.
    fn closing(&self) {}

    /// Runs once the slot hid the panel, as another replaced it or the slot closed.
    fn closed(&self) {}
}

/// How the slot changed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SlotChange {
    pub(crate) closed: Option<SidePanel>,
    pub(crate) opened: Option<SidePanel>,
}

pub(crate) struct SidePanelView {
    side: SidePanelSide,
    panes: gtk4::Paned,
    /// Stacks the panels, so one closing fades over the one replacing it.
    column: gtk4::Overlay,
    panels: RefCell<Vec<SlotEntry>>,
    shown: Rc<Cell<Option<SidePanel>>>,
    /// The window's width before it is allocated, which places the divider of a panel open at
    /// launch.
    window_width_default_px: i32,
}

#[derive(Clone)]
struct SlotEntry {
    panel: SidePanel,
    content: Rc<dyn SlotPanel>,
    motion: Motion,
    /// Set while the panel closes: its [`SlotPanel::closed`] waits until the motion hid it, so
    /// the panel keeps what it showed while it leaves.
    closing: Rc<Cell<bool>>,
}

impl SlotEntry {
    /// Shows the panel; one reopened while it closed first finishes that close.
    fn open(&self, travels: bool) {
        if self.closing.replace(false) {
            self.content.closed();
        }
        self.motion.set_travels(travels);
        self.motion.open();
    }

    fn close(&self, travels: bool) {
        self.content.closing();
        self.closing.set(true);
        self.motion.set_travels(travels);
        self.motion.close();
    }
}

impl SidePanelView {
    /// The slot on `side` of `content`, which keeps its own minimum width.
    pub(crate) fn new(
        content: &impl IsA<gtk4::Widget>,
        side: SidePanelSide,
        window_width_default_px: i32,
    ) -> Self {
        let column = gtk4::Overlay::builder().visible(false).build();
        let (start, end) = match side {
            SidePanelSide::Start => (column.upcast_ref::<gtk4::Widget>(), content.upcast_ref()),
            SidePanelSide::End => (content.upcast_ref(), column.upcast_ref::<gtk4::Widget>()),
        };
        let panes = gtk4::Paned::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .start_child(start)
            .end_child(end)
            .resize_start_child(side == SidePanelSide::End)
            .resize_end_child(side == SidePanelSide::Start)
            .shrink_start_child(false)
            .shrink_end_child(false)
            .wide_handle(true)
            .build();
        Self {
            side,
            panes,
            column,
            panels: RefCell::default(),
            shown: Rc::default(),
            window_width_default_px,
        }
    }

    pub(crate) const fn widget(&self) -> &gtk4::Paned {
        &self.panes
    }

    /// Starts the slot's panels and its divider `top_inset` logical pixels below its top edge,
    /// below a band there, while its content runs up beneath the band.
    pub(crate) fn set_top_inset(&self, top_inset: u32) {
        let margin = i32::try_from(top_inset).unwrap_or(i32::MAX);
        self.column.set_margin_top(margin);
        // GtkPaned's divider is its child with the `separator` CSS name.
        let divider = std::iter::successors(self.panes.first_child(), WidgetExt::next_sibling)
            .find(|child| child.css_name() == "separator");
        if let Some(divider) = divider {
            divider.set_margin_top(margin);
        }
    }

    /// Whether the shown panel holds the keyboard, so it can handle dismissal first.
    pub(crate) fn has_focus(&self) -> bool {
        self.shown.get().is_some()
            && self
                .column
                .root()
                .and_then(|root| root.focus())
                .is_some_and(|focus| {
                    &focus == self.column.upcast_ref::<gtk4::Widget>()
                        || focus.is_ancestor(&self.column)
                })
    }

    /// Adds `content` as the slot's `panel`, hidden until the slot shows it.
    pub(crate) fn add(&self, panel: SidePanel, content: Rc<dyn SlotPanel>) {
        let widget = content.widget();
        widget.set_vexpand(true);
        let motion = Motion::sliding(&widget, self.side);
        let bin = motion.widget();
        self.column.add_overlay(bin);
        self.column.set_measure_overlay(bin, true);
        let closing: Rc<Cell<bool>> = Rc::default();
        // A closed panel hears so once hidden, and the slot collapses once the last panel finished
        // closing, unless one opened meanwhile.
        let hidden = Rc::downgrade(&content);
        let hiding = Rc::clone(&closing);
        let shown = Rc::clone(&self.shown);
        let column = self.column.downgrade();
        bin.connect_visible_notify(move |bin| {
            if !bin.is_visible()
                && hiding.replace(false)
                && let Some(content) = hidden.upgrade()
            {
                content.closed();
            }
            let Some(column) = column.upgrade() else {
                return;
            };
            let panel_shows = std::iter::successors(column.first_child(), WidgetExt::next_sibling)
                .any(|child| child.is_visible());
            if shown.get().is_none() && !panel_shows {
                column.set_visible(false);
            }
        });
        self.panels.borrow_mut().push(SlotEntry {
            panel,
            content,
            motion,
            closing,
        });
    }

    /// Shows `panel` alone, or hides the slot; `None` when the slot already showed it.
    pub(crate) fn show(&self, panel: Option<SidePanel>) -> Option<SlotChange> {
        let closed = self.shown.replace(panel);
        if closed == panel {
            return None;
        }
        let entries: Vec<_> = self.panels.borrow().clone();
        if panel.is_some() {
            self.column.set_visible(true);
        }
        let travels = closed.is_none() || panel.is_none();
        let mut opened = None;
        for entry in &entries {
            if Some(entry.panel) == panel {
                entry.open(travels);
                opened = Some(Rc::clone(&entry.content));
            } else if Some(entry.panel) == closed {
                entry.close(travels);
            }
        }
        if panel.is_some() && !self.panes.is_position_set() {
            let position = match self.side {
                SidePanelSide::Start => SLOT_WIDTH_DEFAULT_PX,
                SidePanelSide::End => {
                    let width = match self.panes.width() {
                        0 => self.window_width_default_px,
                        width => width,
                    };
                    width - SLOT_WIDTH_DEFAULT_PX
                }
            };
            self.panes.set_position(position);
        }
        if let Some(content) = opened {
            content.opened();
        }
        Some(SlotChange {
            closed,
            opened: panel,
        })
    }
}
