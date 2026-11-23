//! The Agents sidebar as a column over the stage's start edge, after the MUX-0343 glass
//! decisions: the terminal's picture runs on beneath it while the terminal keeps its text grid
//! beside it and blurs the strip the column covers.
//!
//! The column slides in from the window's left edge while it fades in, as side panels do, and its
//! glass fades with it. A handle on its right edge resizes it: through the drag the edge keeps
//! the distance from the pointer it had where the drag pressed, read on the stage, which stays put,
//! rather than on the handle, which moves with the edge. The edge stops at the column's narrowest
//! width and at the widest that leaves the terminal its minimum, and follows the pointer again
//! once it comes back; the stage's minimum width makes room for both. The grid moves once as the
//! column opens, once after it closed, and once as a resize ends, so the terminal's multiplexer
//! reflows once for each; meanwhile only the glass follows the column. The window hears every
//! change through [`ColumnChange`] and asks the column where it stands. Under a band over the
//! stage's top edge, as the session window's top bar is, the column starts below the band.

use std::{cell::Cell, rc::Rc, time::Duration};

use gtk4::{gdk, glib, graphene, prelude::*};
use mimux_gui::window_shell::side_panel::{SidePanel, SidePanelSide};

use crate::{
    agents_panel::PANEL_WIDTH_MIN_PX,
    agents_sidebar::AgentsSidebar,
    motion::{CLOSE_DURATION, FadeDriver, FrameTime, Motion, OPEN_DURATION},
    side_panel_view::{SlotChange, SlotPanel},
    surface_layout::StartColumn,
};

/// The column's width before the window remembers one.
pub(crate) const COLUMN_WIDTH_DEFAULT_PX: u32 = 400;
/// How far the resize handle reaches on either side of the column's edge.
const HANDLE_REACH_PX: i32 = 4;

/// What changed about the column.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ColumnChange {
    /// How it shows: it opened or closed, its glass faded, or a resize moved its edge.
    Showing,
    /// Whether the keyboard is within it.
    Focus,
    /// A resize ended at a new width to remember.
    Resized,
}

/// Hears the column's changes.
pub(crate) type ColumnChanged = Rc<dyn Fn(ColumnChange)>;

pub(crate) struct AgentsColumn {
    root: gtk4::Overlay,
    sidebar: Rc<AgentsSidebar>,
    motion: Motion,
    shared: Rc<ColumnState>,
}

/// Whether the column shows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ColumnShowing {
    Closed,
    Open,
    /// The closing motion runs; the sidebar hears it closed once the motion hid the column.
    Closing,
}

/// What the column's handlers share.
struct ColumnState {
    stage: glib::WeakRef<gtk4::Overlay>,
    width: Cell<ColumnWidth>,
    /// The height of the band over the stage's top edge that the column starts below.
    top_inset: Cell<u32>,
    /// The terminal's minimum width, which the column leaves it.
    terminal_width_min: u32,
    showing: Cell<ColumnShowing>,
    fade: FadeDriver,
    focused: Cell<bool>,
    changed: ColumnChanged,
}

impl ColumnState {
    /// The column asking for `width`, as the stage lays it out.
    fn column(&self, width: u32) -> StartColumn {
        StartColumn {
            width,
            width_min: PANEL_WIDTH_MIN_PX.unsigned_abs(),
            surface_width_min: self.terminal_width_min,
        }
    }

    fn shown_width(&self) -> u32 {
        self.width.get().shown()
    }

    fn stage_width(&self) -> u32 {
        self.stage
            .upgrade()
            .map_or(0, |stage| stage.width().unsigned_abs())
    }

    /// The widths the column may take on the stage as it stands: the widest is what the stage
    /// lays out for a column asking for any width.
    fn width_range(&self) -> WidthRange {
        WidthRange::new(
            PANEL_WIDTH_MIN_PX.unsigned_abs(),
            self.column(u32::MAX).width_beside(self.stage_width()),
        )
    }

    /// Where the pointer that drives `drag` stands on the stage. GTK gives a gesture's points in
    /// its widget's coordinates, and the handle moves with the column's edge, so offsets in them
    /// would subtract the handle's last move from each step and swing the edge back and forth.
    fn pointer_x(&self, drag: &gtk4::GestureDrag) -> Option<f64> {
        let stage = self.stage.upgrade()?;
        let handle = drag.widget()?;
        let (x, y) = drag.point(drag.current_sequence().as_ref())?;
        #[expect(
            clippy::cast_possible_truncation,
            reason = "graphene points are single precision"
        )]
        let point = graphene::Point::new(x as f32, y as f32);
        handle
            .compute_point(&stage, &point)
            .map(|point| f64::from(point.x()))
    }

    /// Ends the closing the motion finished; returns whether one ran.
    fn finish_closing(&self) -> bool {
        let closing = self.showing.get() == ColumnShowing::Closing;
        if closing {
            self.showing.set(ColumnShowing::Closed);
        }
        closing
    }

    /// Lays the column out again at the width it shows, and tells the window.
    fn moved(&self) {
        if let Some(stage) = self.stage.upgrade() {
            stage.queue_allocate();
        }
        (self.changed)(ColumnChange::Showing);
    }

    /// The stage's minimum width, which keeps room for the column beside the terminal while the
    /// column shows.
    fn stage_width_min(&self, column_shows: bool) -> i32 {
        let column = if column_shows { PANEL_WIDTH_MIN_PX } else { 0 };
        i32::try_from(self.terminal_width_min)
            .unwrap_or(i32::MAX)
            .saturating_add(column)
    }
}

impl AgentsColumn {
    /// Lays `sidebar` over `stage`'s start edge, above the overlays the stage holds so far and
    /// below those added later, asking for `width` and leaving the terminal `terminal_width_min`
    /// beside it; `changed` hears what changes.
    pub(crate) fn new(
        stage: &gtk4::Overlay,
        sidebar: Rc<AgentsSidebar>,
        width: u32,
        terminal_width_min: u32,
        changed: ColumnChanged,
    ) -> Rc<Self> {
        let content = sidebar.widget();
        content.set_vexpand(true);
        content.set_margin_end(HANDLE_REACH_PX);
        let handle = gtk4::Box::builder()
            .width_request(HANDLE_REACH_PX * 2)
            .halign(gtk4::Align::End)
            .vexpand(true)
            .css_classes(["agents-column-handle"])
            .build();
        handle.set_cursor_from_name(Some("col-resize"));
        let root = gtk4::Overlay::builder()
            .child(&content)
            .css_classes(["agents-column"])
            .build();
        root.add_overlay(&handle);
        let motion = Motion::sliding(&root, SidePanelSide::Start);
        stage.add_overlay(motion.widget());
        let shared = Rc::new(ColumnState {
            stage: stage.downgrade(),
            width: Cell::new(ColumnWidth::new(
                width.max(PANEL_WIDTH_MIN_PX.unsigned_abs()),
            )),
            top_inset: Cell::new(0),
            terminal_width_min,
            showing: Cell::new(ColumnShowing::Closed),
            fade: FadeDriver::hidden(),
            focused: Cell::new(false),
            changed,
        });
        let column = Rc::new(Self {
            root,
            sidebar,
            motion,
            shared,
        });
        column.place_on(stage);
        column.follow_resizes(&handle);
        column.follow_visibility();
        column.follow_focus();
        column.follow_stage_minimum();
        stage.set_width_request(column.shared.stage_width_min(false));
        column
    }

    /// The column takes the stage's height below its top inset and the width it shows there.
    fn place_on(&self, stage: &gtk4::Overlay) {
        let bin = self.motion.widget().downgrade();
        let shared = Rc::clone(&self.shared);
        stage.connect_get_child_position(move |stage, child| {
            let bin = bin.upgrade()?;
            if child != bin.upcast_ref::<gtk4::Widget>() {
                return None;
            }
            let width = shared
                .column(shared.shown_width())
                .width_beside(stage.width().unsigned_abs());
            let width = i32::try_from(width)
                .unwrap_or(i32::MAX)
                .saturating_add(HANDLE_REACH_PX);
            // GTK expects a widget measured before it is allocated. The overlay's own placement
            // measures, and this one replaces it.
            bin.measure(gtk4::Orientation::Horizontal, -1);
            bin.measure(gtk4::Orientation::Vertical, width);
            let top = i32::try_from(shared.top_inset.get())
                .unwrap_or(i32::MAX)
                .min(stage.height());
            Some(gdk::Rectangle::new(0, top, width, stage.height() - top))
        });
    }

    /// The handle resizes the column, which shows each step at once and remembers the width
    /// once the drag ends; a cancelled drag goes back to the width it remembered.
    fn follow_resizes(&self, handle: &gtk4::Box) {
        let drag = gtk4::GestureDrag::new();
        let shared = Rc::clone(&self.shared);
        drag.connect_drag_begin(move |drag, _, _| {
            if let Some(pointer_x) = shared.pointer_x(drag) {
                let width = shared.width.get();
                shared
                    .width
                    .set(width.begin(pointer_x, shared.width_range()));
            }
        });
        let shared = Rc::clone(&self.shared);
        drag.connect_drag_update(move |drag, _, _| {
            let Some(pointer_x) = shared.pointer_x(drag) else {
                return;
            };
            let width = shared.width.get();
            let followed = width.follow(pointer_x, shared.width_range());
            if followed != width {
                shared.width.set(followed);
                shared.moved();
            }
        });
        let shared = Rc::clone(&self.shared);
        drag.connect_drag_end(move |_, _, _| {
            let width = shared.width.get();
            if width.resize.is_none() {
                return;
            }
            let ended = width.end();
            shared.width.set(ended);
            (shared.changed)(if ended.asked == width.asked {
                ColumnChange::Showing
            } else {
                ColumnChange::Resized
            });
        });
        let shared = Rc::clone(&self.shared);
        drag.connect_cancel(move |_, _| {
            let width = shared.width.get();
            if width.resize.is_some() {
                shared.width.set(width.cancel());
                shared.moved();
            }
        });
        handle.add_controller(drag);
    }

    /// Once the closing motion hid the column, the sidebar hears it closed and the window that
    /// the column no longer covers the terminal.
    fn follow_visibility(&self) {
        let shared = Rc::clone(&self.shared);
        let sidebar = Rc::downgrade(&self.sidebar);
        self.motion.widget().connect_visible_notify(move |bin| {
            if bin.is_visible() {
                return;
            }
            if shared.finish_closing()
                && let Some(sidebar) = sidebar.upgrade()
            {
                sidebar.closed();
            }
            shared.fade.settle(0.0);
            (shared.changed)(ColumnChange::Showing);
        });
    }

    fn follow_focus(&self) {
        let focus = gtk4::EventControllerFocus::new();
        let shared = Rc::clone(&self.shared);
        focus.connect_contains_focus_notify(move |focus| {
            if shared.focused.replace(focus.contains_focus()) != focus.contains_focus() {
                (shared.changed)(ColumnChange::Focus);
            }
        });
        self.root.add_controller(focus);
    }

    /// While the column shows, the stage keeps room for it beside the terminal.
    fn follow_stage_minimum(&self) {
        let shared = Rc::clone(&self.shared);
        self.motion.widget().connect_visible_notify(move |bin| {
            if let Some(stage) = shared.stage.upgrade() {
                stage.set_width_request(shared.stage_width_min(bin.is_visible()));
            }
        });
    }

    /// Starts the column `top_inset` logical pixels below the stage's top edge, below a band
    /// there.
    pub(crate) fn set_top_inset(&self, top_inset: u32) {
        if self.shared.top_inset.replace(top_inset) != top_inset
            && let Some(stage) = self.shared.stage.upgrade()
        {
            stage.queue_allocate();
        }
    }

    /// Opens or closes the column; `None` when it already stood so.
    pub(crate) fn show(&self, open: bool) -> Option<SlotChange> {
        let showing = self.shared.showing.get();
        if (showing == ColumnShowing::Open) == open {
            return None;
        }
        if open {
            self.shared.showing.set(ColumnShowing::Open);
            if showing == ColumnShowing::Closing {
                self.sidebar.closed();
            }
            self.motion.open();
            self.fade_glass(1.0, OPEN_DURATION);
            self.sidebar.opened();
        } else {
            self.sidebar.closing();
            self.shared.showing.set(ColumnShowing::Closing);
            self.motion.close();
            self.fade_glass(0.0, CLOSE_DURATION);
        }
        (self.shared.changed)(ColumnChange::Showing);
        let panel = Some(SidePanel::Agents);
        Some(if open {
            SlotChange {
                closed: None,
                opened: panel,
            }
        } else {
            SlotChange {
                closed: panel,
                opened: None,
            }
        })
    }

    /// Fades the glass to `strength` over `duration` from where it stands, telling the window at
    /// each frame. Without motion it settles at once, which the caller tells the window.
    fn fade_glass(&self, strength: f32, duration: Duration) {
        let changed = Rc::clone(&self.shared.changed);
        self.shared
            .fade
            .fade(&self.root, strength, duration, move |_| {
                changed(ColumnChange::Showing);
            });
    }

    /// The column the terminal's grid keeps clear of: the width it asks for from the moment it
    /// opens until the closing motion hid it, else none. A resize in progress moves no grid.
    pub(crate) fn inset(&self) -> StartColumn {
        let width = if self.motion.widget().is_visible() {
            self.shared.width.get().asked
        } else {
            0
        };
        self.shared.column(width)
    }

    /// The column the terminal's glass covers and how strongly, while the column shows.
    pub(crate) fn glass(&self) -> Option<(StartColumn, f32)> {
        if !self.motion.widget().is_visible() {
            return None;
        }
        Some((
            self.shared.column(self.shared.shown_width()),
            self.shared.fade.strength_at(FrameTime::now(&self.root)),
        ))
    }

    /// The width the column asks for, which the window remembers.
    pub(crate) fn width(&self) -> u32 {
        self.shared.width.get().asked
    }

    /// Whether the keyboard is within the open column, so it can handle dismissal first.
    pub(crate) fn has_focus(&self) -> bool {
        self.shared.showing.get() == ColumnShowing::Open && self.shared.focused.get()
    }
}

/// The column's width: the one it asks for, and a resize's in progress.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ColumnWidth {
    /// The width the column asks for, the one the window remembers.
    asked: u32,
    resize: Option<ColumnResize>,
}

/// A resize in progress.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ColumnResize {
    /// How far right of the column's edge the drag pressed, in stage pixels; negative left of it.
    grab_offset_px: f64,
    /// The width the resize shows.
    width: u32,
}

/// The widths the column may take on a stage: its narrowest, and the widest that leaves the
/// terminal its minimum, but never below the narrowest.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct WidthRange {
    min: u32,
    max: u32,
}

impl WidthRange {
    fn new(min: u32, max: u32) -> Self {
        Self {
            min,
            max: max.max(min),
        }
    }

    /// The width within the range nearest `pixels`, in whole pixels.
    fn nearest(self, pixels: f64) -> u32 {
        let clamped = pixels
            .round()
            .clamp(f64::from(self.min), f64::from(self.max));
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped between two u32 widths"
        )]
        let width = clamped as u32;
        width
    }
}

impl ColumnWidth {
    const fn new(asked: u32) -> Self {
        Self {
            asked,
            resize: None,
        }
    }

    /// The width the column shows: a resize's, else the one it asks for.
    fn shown(self) -> u32 {
        self.resize.map_or(self.asked, |resize| resize.width)
    }

    /// Begins a resize with the pointer at `pointer_x` on the stage, near the column's edge where
    /// `range` lays it out.
    fn begin(self, pointer_x: f64, range: WidthRange) -> Self {
        let width = range.nearest(f64::from(self.shown()));
        Self {
            resize: Some(ColumnResize {
                grab_offset_px: pointer_x - f64::from(width),
                width,
            }),
            ..self
        }
    }

    /// The resize with the pointer at `pointer_x` on the stage: the column's edge keeps the
    /// distance from it that the drag pressed at, as far as `range` allows. Without a resize, no
    /// change.
    fn follow(self, pointer_x: f64, range: WidthRange) -> Self {
        let Some(resize) = self.resize else {
            return self;
        };
        Self {
            resize: Some(ColumnResize {
                width: range.nearest(pointer_x - resize.grab_offset_px),
                ..resize
            }),
            ..self
        }
    }

    /// Ends the resize; the column asks for the width it showed from then on.
    fn end(self) -> Self {
        Self::new(self.shown())
    }

    /// Abandons the resize for the width the column asked for before it.
    fn cancel(self) -> Self {
        Self::new(self.asked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 1360-pixel stage that leaves the terminal 320 pixels beside a column at least 200 wide.
    const RANGE: WidthRange = WidthRange {
        min: 200,
        max: 1040,
    };

    #[test]
    fn the_edge_keeps_the_distance_from_the_pointer_that_the_drag_pressed_at() {
        let pressed = ColumnWidth::new(400).begin(403.0, RANGE);
        assert_eq!(pressed.shown(), 400);
        assert_eq!(pressed.follow(403.0, RANGE).shown(), 400);
        assert_eq!(pressed.follow(503.0, RANGE).shown(), 500);
        assert_eq!(pressed.follow(353.4, RANGE).shown(), 350);
        assert_eq!(pressed.follow(353.6, RANGE).shown(), 351);
        let left_of_edge = ColumnWidth::new(400).begin(397.0, RANGE);
        assert_eq!(left_of_edge.follow(497.0, RANGE).shown(), 500);
    }

    #[test]
    fn the_edge_rests_at_either_limit_and_meets_the_pointer_again_on_its_way_back() {
        let pressed = ColumnWidth::new(400).begin(403.0, RANGE);
        let steps = [
            (1043.0, 1040),
            (1400.0, 1040),
            (1200.0, 1040),
            (1000.0, 997),
            (203.0, 200),
            (-80.0, 200),
            (150.0, 200),
            (253.0, 250),
        ];
        let mut width = pressed;
        for (pointer_x, shown) in steps {
            width = width.follow(pointer_x, RANGE);
            assert_eq!(width.shown(), shown, "pointer at {pointer_x}");
            assert_eq!(width, pressed.follow(pointer_x, RANGE));
        }
    }

    #[test]
    fn a_drag_on_a_stage_too_narrow_for_the_asked_width_starts_from_the_width_shown() {
        let narrow = WidthRange::new(200, 280);
        let pressed = ColumnWidth::new(400).begin(283.0, narrow);
        assert_eq!(pressed.shown(), 280);
        assert_eq!(pressed.follow(253.0, narrow).shown(), 250);
        assert_eq!(WidthRange::new(200, 120).nearest(600.0), 200);
    }

    #[test]
    fn a_released_drag_keeps_its_width_and_a_cancelled_one_restores_the_asked_width() {
        let dragged = ColumnWidth::new(400)
            .begin(403.0, RANGE)
            .follow(603.0, RANGE);
        assert_eq!(dragged.end(), ColumnWidth::new(600));
        assert_eq!(dragged.cancel(), ColumnWidth::new(400));
        assert_eq!(ColumnWidth::new(400).follow(603.0, RANGE).shown(), 400);
    }
}
