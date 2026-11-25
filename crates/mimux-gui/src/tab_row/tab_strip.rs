//! The tab row's tabs, those leaving among them: lays each tab's content out where
//! [`TabMotions`] says it stands, fades and clips it while it moves, and draws each project run's
//! underline beneath, as [`strip_layout`](super::strip_layout) places them, held while the pointer
//! that saw a tab leave stays over the strip, as [`StripHold`] decides, and the shown tab's glow
//! beneath its content, as [`TabGlows`] decides. One tick callback runs while a tab moves, the tabs
//! widen, a glow rises, fades, or dims, or the row scrolls to a newly shown tab, and none while the
//! row rests.

mod drag;
#[cfg(test)]
mod tests;

use gtk4::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};
use mimux_gui::window_shell::row::{ProjectRun, TabRowKey, project_runs};
use mimux_models::ProjectId;

use super::{
    strip_hold::{LiveChange, StripHold},
    strip_layout::{self, RunUnderline, StripTab, TabPlace},
    tab_content::{TabContent, snapshot_with_faded_end},
    tab_drag::Slide,
    tab_glow::{GlowColor, GlowPaint, TabGlowLook, TabGlows},
    tab_motion::{MotionClock, Presence, StandingTab, TabMotions},
};
use crate::motion::{self, FrameTime};

const UNDERLINE_HEIGHT_PX: i32 = 3;
const UNDERLINE_SPACING_PX: i32 = 2;
/// The room below the tabs' content that their underlines take.
pub(super) const UNDERLINE_ROOM_PX: i32 = UNDERLINE_SPACING_PX + UNDERLINE_HEIGHT_PX;
const UNDERLINE_ALPHA: f32 = 0.9;

/// A live tab of the row, in order.
pub(super) struct StripEntry {
    pub(super) key: TabRowKey,
    pub(super) content: TabContent,
    pub(super) project: Option<ProjectUnderline>,
    /// Whether the tab is the row's shown tab, which glows.
    pub(super) selected: bool,
}

/// The project whose run a tab joins, and the run's underline color.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ProjectUnderline {
    pub(super) project: ProjectId,
    pub(super) rgb: [u8; 3],
}

glib::wrapper! {
    pub(crate) struct TabStrip(ObjectSubclass<imp::TabStrip>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl TabStrip {
    pub(super) fn new() -> Self {
        let strip: Self = glib::Object::new();
        strip.add_controller(strip.hover_controller());
        strip
    }

    /// Notes the pointer moving over the strip, and lets held tabs widen once it leaves, unless it
    /// drags a tab. A touch moves no pointer over the strip.
    fn hover_controller(&self) -> gtk4::EventControllerMotion {
        let controller = gtk4::EventControllerMotion::new();
        let strip = self.downgrade();
        controller.connect_motion(move |controller, _, _| {
            let touch = controller
                .current_event_device()
                .is_some_and(|device| device.source() == gdk::InputSource::Touchscreen);
            if let Some(strip) = strip.upgrade().filter(|_| !touch) {
                strip.imp().hovered.set(true);
            }
        });
        let strip = self.downgrade();
        controller.connect_leave(move |_| {
            if let Some(strip) = strip.upgrade() {
                strip.pointer_left();
            }
        });
        controller
    }

    fn pointer_left(&self) {
        self.imp().hovered.set(false);
        if !self.is_dragging() {
            self.release_hold();
        }
    }

    /// Holds the tabs as they stand when one leaves under the pointer, and lets them widen once
    /// one comes, as the row's tabs go from those live now to `keys`.
    fn follow_hold(&self, keys: &[TabRowKey]) {
        let imp = self.imp();
        let now = self.now();
        let change = {
            let motions = imp.motions.borrow();
            let live: Vec<&TabRowKey> = motions
                .standing(now)
                .filter(|tab| !tab.leaving)
                .map(|tab| tab.key)
                .collect();
            LiveChange::between(&live, keys)
        };
        match change {
            LiveChange::Came => self.release_hold(),
            LiveChange::Left { last } if imp.hovered.get() => {
                let hold = strip_layout::hold(
                    &self.strip_tabs(now),
                    self.width(),
                    imp.hold.get().fill(now),
                    last,
                );
                imp.hold.set(StripHold::Held(hold));
            }
            LiveChange::Left { .. } | LiveChange::Kept => {}
        }
    }

    /// Lets held tabs widen to the whole strip.
    fn release_hold(&self) {
        let imp = self.imp();
        let hold = imp.hold.get();
        let released = hold.release(self.motion_clock());
        if released == hold {
            return;
        }
        imp.hold.set(released);
        self.queue_allocate();
        if released.is_widening() {
            self.tick_while_needed();
        }
    }

    /// Shows `entries`, the row's live tabs in order: a new tab grows in, a missing one shrinks
    /// out where it stood, and a tab whose key comes back with another content keeps its place
    /// with the new content.
    pub(super) fn show(&self, entries: Vec<StripEntry>) {
        let imp = self.imp();
        let keys: Vec<TabRowKey> = entries.iter().map(|entry| entry.key.clone()).collect();
        let focused = entries
            .iter()
            .find(|entry| entry.selected)
            .map(|entry| entry.key.clone());
        self.follow_row_while_dragging(&keys);
        self.follow_hold(&keys);
        let clock = self.motion_clock();
        let focused_came = focused.as_ref().is_some_and(|key| !self.is_live(key));
        let change = imp.motions.borrow_mut().follow(&keys, clock);
        let mut relaid = change.changed;
        let mut redrawn = false;
        for entry in entries {
            match self.show_entry(entry) {
                EntryChange::Relaid => relaid = true,
                EntryChange::Redrawn => redrawn = true,
                EntryChange::Unchanged => {}
            }
        }
        self.remove_reaped(&change.reaped);
        if relaid {
            self.order_slots();
            self.queue_resize();
        } else if redrawn {
            // Laying the tabs out again reads their projects' runs and colors.
            self.queue_allocate();
            self.queue_draw();
        }
        self.follow_focus(focused.as_ref(), focused_came, clock);
        if imp.motions.borrow().is_moving() || imp.glows.borrow().is_moving(self.now()) {
            self.tick_while_needed();
        }
    }

    /// Whether the tab showing `key` stands in the row and is not leaving it.
    fn is_live(&self, key: &TabRowKey) -> bool {
        self.imp()
            .motions
            .borrow()
            .standing(self.now())
            .any(|tab| tab.key == key && !tab.leaving)
    }

    /// Glows the focused tab, the one showing `focused`, and fades the others' glows on `clock`;
    /// a focused tab that `came` into the row and stands there whole already, as a window's first
    /// or restored tabs come at once, glows at once.
    fn follow_focus(&self, focused: Option<&TabRowKey>, came: bool, clock: MotionClock) {
        let imp = self.imp();
        let at_once = came
            && focused.is_some_and(|key| {
                imp.motions
                    .borrow()
                    .standing(self.now())
                    .any(|tab| tab.key == key && tab.presence == Presence::SHOWN)
            });
        let clock = if at_once { MotionClock::Instant } else { clock };
        if imp.glows.borrow_mut().focus(focused, clock) {
            self.queue_draw();
        }
    }

    /// Dims every glow while the window is in the background, as GTK's backdrop state marks it,
    /// and raises them again once it is active.
    fn follow_window_activity(&self) {
        let imp = self.imp();
        let active = !self.state_flags().contains(gtk4::StateFlags::BACKDROP);
        if !imp
            .glows
            .borrow_mut()
            .follow_window(active, self.motion_clock())
        {
            return;
        }
        self.queue_draw();
        if imp.glows.borrow().is_moving(self.now()) {
            self.tick_while_needed();
        }
    }

    /// Draws the shown tab's glow in `look`, as a development scene compares looks.
    pub(super) fn set_glow_look(&self, look: TabGlowLook) {
        if self.imp().glow_look.replace(look) != look {
            self.queue_draw();
        }
    }

    /// Parents a new tab's content, or swaps in the content a returning tab comes back with.
    fn show_entry(&self, entry: StripEntry) -> EntryChange {
        let mut slots = self.imp().slots.borrow_mut();
        let Some(slot) = slots.iter_mut().find(|slot| slot.key == entry.key) else {
            entry.content.set_parent(self);
            slots.push(Slot {
                key: entry.key,
                content: entry.content,
                project: entry.project,
                run_slide: Slide::SETTLED,
                tab_slide: Slide::SETTLED,
            });
            return EntryChange::Relaid;
        };
        let mut change = EntryChange::Unchanged;
        if slot.project != entry.project {
            slot.project = entry.project;
            change = EntryChange::Redrawn;
        }
        if slot.content != entry.content {
            slot.content.unparent();
            entry.content.set_parent(self);
            slot.content = entry.content;
            change = EntryChange::Relaid;
        }
        change
    }

    /// Scrolls the row to where the tab showing `key` comes to rest, over the time a tab takes
    /// to grow in, so that a tab growing at the row's end stays in view as it grows.
    pub(super) fn keep_in_view(&self, key: TabRowKey) {
        let Some(adjustment) = self.scroll_adjustment().filter(|_| !self.is_dragging()) else {
            return;
        };
        let from_px = adjustment.value();
        let Some(to_px) = self.scroll_showing_at_rest(&key, from_px) else {
            return;
        };
        if (to_px - from_px).abs() < 0.5 {
            self.imp().kept_in_view.replace(None);
            return;
        }
        match self.motion_clock() {
            MotionClock::Animated(now) => {
                self.imp().kept_in_view.replace(Some(KeptInView {
                    key,
                    from_px,
                    started: now,
                }));
                self.tick_while_needed();
            }
            MotionClock::Instant => {
                self.imp().kept_in_view.replace(None);
                self.scroll(to_px, FrameTime::SETTLED);
            }
        }
    }

    fn motion_clock(&self) -> MotionClock {
        FrameTime::animating(self).map_or(MotionClock::Instant, MotionClock::Animated)
    }

    fn now(&self) -> FrameTime {
        FrameTime::now(self)
    }

    fn remove_reaped(&self, reaped: &[TabRowKey]) {
        if reaped.is_empty() {
            return;
        }
        self.imp().glows.borrow_mut().forget(reaped);
        self.imp().slots.borrow_mut().retain(|slot| {
            let gone = reaped.contains(&slot.key);
            if gone {
                slot.content.unparent();
            }
            !gone
        });
    }

    /// Orders the slots, and the strip's children with them, as the row's tabs stand.
    fn order_slots(&self) {
        let imp = self.imp();
        let motions = imp.motions.borrow();
        let order: Vec<&TabRowKey> = motions.standing(self.now()).map(|tab| tab.key).collect();
        let mut slots = imp.slots.borrow_mut();
        debug_assert_eq!(slots.len(), order.len());
        slots.sort_by_key(|slot| order.iter().position(|key| **key == slot.key));
        let mut previous: Option<&TabContent> = None;
        for slot in slots.iter() {
            slot.content.insert_after(self, previous);
            previous = Some(&slot.content);
        }
    }

    fn tick_while_needed(&self) {
        let imp = self.imp();
        if imp.tick.borrow().is_some() {
            return;
        }
        let tick = self
            .add_tick_callback(|strip, clock| strip.tick(FrameTime::from_us(clock.frame_time())));
        imp.tick.replace(Some(tick));
    }

    fn tick(&self, now: FrameTime) -> glib::ControlFlow {
        let imp = self.imp();
        let change = imp.motions.borrow_mut().advance(now);
        self.remove_reaped(&change.reaped);
        if change.changed {
            self.queue_resize();
        }
        let hold = imp.hold.get();
        imp.hold.set(hold.advance(now));
        if hold.is_widening() {
            self.queue_allocate();
        }
        let keeping_in_view = self.scroll_kept_into_view(now);
        self.autoscroll();
        let sliding = self.slides_moving(now);
        // The frame after the last slide draws every tab where it rests.
        if sliding || imp.slid.replace(sliding) {
            self.queue_draw();
        }
        let glowing = imp.glows.borrow().is_moving(now);
        imp.glows.borrow_mut().advance(now);
        // As for slides, the frame after the last glow's motion draws it at rest.
        if glowing || imp.glowed.replace(glowing) {
            self.queue_draw();
        }
        if imp.motions.borrow().is_moving()
            || imp.hold.get().is_widening()
            || keeping_in_view
            || sliding
            || glowing
            || self.is_dragging()
            || imp.settle.borrow().is_some()
        {
            return glib::ControlFlow::Continue;
        }
        // Breaking removes the callback, which must not be removed again.
        drop(imp.tick.take());
        glib::ControlFlow::Break
    }

    /// Moves the scroll along toward the tab kept in view, returning whether it stays kept: until
    /// the scroll arrived and the strip settled.
    fn scroll_kept_into_view(&self, now: FrameTime) -> bool {
        let imp = self.imp();
        let Some(kept) = imp.kept_in_view.borrow().clone() else {
            return false;
        };
        let Some(to_px) = self.scroll_showing_at_rest(&kept.key, kept.from_px) else {
            imp.kept_in_view.replace(None);
            return false;
        };
        let progress = now.progress_since(kept.started, motion::OPEN_DURATION);
        let eased = motion::ease_out_cubic(progress);
        self.scroll(kept.from_px + (to_px - kept.from_px) * eased, now);
        let arrived = progress >= 1.0 && !imp.motions.borrow().is_moving();
        if arrived {
            imp.kept_in_view.replace(None);
        }
        !arrived
    }

    fn scroll_adjustment(&self) -> Option<gtk4::Adjustment> {
        self.parent()
            .and_downcast::<gtk4::Viewport>()?
            .hadjustment()
    }

    /// The scroll nearest `from_px` that shows the tab with `key` once every tab came to rest.
    fn scroll_showing_at_rest(&self, key: &TabRowKey, from_px: f64) -> Option<f64> {
        let page_px = self.parent()?.width();
        let tabs = self.strip_tabs(FrameTime::SETTLED);
        let width_px = strip_layout::width_min(&tabs).max(page_px);
        let fill = self.imp().hold.get().fill(FrameTime::SETTLED);
        let (places, _) = strip_layout::lay_out(&tabs, width_px, fill);
        let index = self
            .imp()
            .slots
            .borrow()
            .iter()
            .position(|slot| slot.key == *key)?;
        let place = places.get(index)?;
        let to_px = strip_layout::scroll_showing(
            from_px,
            f64::from(page_px),
            f64::from(place.x_px),
            f64::from(place.x_px + place.shown_px),
        );
        Some(to_px.clamp(0.0, f64::from(width_px - page_px)))
    }

    /// Scrolls the strip to `value_px` within the width it takes at `now`. Its viewport would
    /// cap the scroll at the width of the last layout, which a growing strip outgrows this frame.
    fn scroll(&self, value_px: f64, now: FrameTime) {
        let (Some(adjustment), Some(page_px)) = (
            self.scroll_adjustment(),
            self.parent().map(|viewport| viewport.width()),
        ) else {
            return;
        };
        let width_px = strip_layout::width_min(&self.strip_tabs(now)).max(page_px);
        let page = f64::from(page_px);
        adjustment.configure(
            value_px.clamp(0.0, f64::from(width_px - page_px)),
            0.0,
            f64::from(width_px),
            page * 0.1,
            page * 0.9,
            page,
        );
    }

    /// The strip's tabs as they stand at `now`, with their content's minimums and runs.
    fn strip_tabs(&self, now: FrameTime) -> Vec<StripTab> {
        let imp = self.imp();
        let slots = imp.slots.borrow();
        let motions = imp.motions.borrow();
        slots
            .iter()
            .zip(motions.standing(now))
            .zip(slot_runs(&slots))
            .map(|((slot, standing), run)| {
                debug_assert_eq!(&slot.key, standing.key);
                let StandingTab {
                    presence, leaving, ..
                } = standing;
                StripTab {
                    presence: presence.get(),
                    leaving,
                    content_min_px: slot.content.measure(gtk4::Orientation::Horizontal, -1).0,
                    run,
                }
            })
            .collect()
    }

    fn measure_tabs(&self, orientation: gtk4::Orientation) -> (i32, i32, i32, i32) {
        if orientation == gtk4::Orientation::Horizontal {
            let width = strip_layout::width_min(&self.strip_tabs(self.now()));
            return (width, width, -1, -1);
        }
        let imp = self.imp();
        let slots = imp.slots.borrow();
        let (minimum, natural) = if slots.is_empty() {
            imp.content_heights.get()
        } else {
            let heights = slots
                .iter()
                .map(|slot| slot.content.measure(orientation, -1))
                .fold(
                    (0, 0),
                    |(minimum, natural), (content_minimum, content_natural, _, _)| {
                        (minimum.max(content_minimum), natural.max(content_natural))
                    },
                );
            imp.content_heights.set(heights);
            heights
        };
        (
            minimum + UNDERLINE_ROOM_PX,
            natural + UNDERLINE_ROOM_PX,
            -1,
            -1,
        )
    }

    fn allocate_tabs(&self, width: i32, height: i32) {
        let imp = self.imp();
        let now = self.now();
        let tabs = self.strip_tabs(now);
        let (places, underlines) = strip_layout::lay_out(&tabs, width, imp.hold.get().fill(now));
        let content_height = (height - UNDERLINE_ROOM_PX).max(0);
        for (slot, place) in imp.slots.borrow_mut().iter_mut().zip(&places) {
            slot.content.size_allocate(
                &gtk4::Allocation::new(place.x_px, 0, place.width_px, content_height),
                -1,
            );
        }
        imp.places.replace(places);
        self.settle_slides(now);
        let slots = imp.slots.borrow();
        imp.underlines.replace(
            underlines
                .into_iter()
                .filter_map(|underline| {
                    let rgb = slots[underline.first].project.as_ref()?.rgb;
                    Some(DrawnUnderline { underline, rgb })
                })
                .collect(),
        );
    }

    fn snapshot_tabs(&self, snapshot: &gtk4::Snapshot) {
        let imp = self.imp();
        let now = self.now();
        let on_top = self.drawn_on_top();
        let shifts: Vec<(f64, f64)> = (0..imp.slots.borrow().len())
            .map(|index| self.shift_px(index, now))
            .collect();
        let lifted = |index: &usize| on_top.as_ref().is_some_and(|top| top.contains(index));
        let draw_order = (0..shifts.len())
            .filter(|index| !lifted(index))
            .chain(on_top.clone().into_iter().flatten());
        for index in draw_order {
            let slots = imp.slots.borrow();
            let places = imp.places.borrow();
            let (Some(slot), Some(place)) = (slots.get(index), places.get(index)) else {
                continue;
            };
            let (run_px, tab_px) = shifts[index];
            let drawn = if lifted(&index) {
                DrawnGlow::OverLifted
            } else {
                DrawnGlow::Beneath
            };
            let glow = self.glow_paint(slot, now).map(drawn);
            self.snapshot_tab(snapshot, &slot.content, *place, run_px + tab_px, glow);
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "widget sizes are far below f32's exact integer range"
        )]
        let (top, height) = (
            (self.height() - UNDERLINE_HEIGHT_PX) as f32,
            UNDERLINE_HEIGHT_PX as f32,
        );
        for DrawnUnderline { underline, rgb } in imp.underlines.borrow().iter() {
            let run_px = shifts.get(underline.first).map_or(0.0, |shift| shift.0);
            #[expect(
                clippy::cast_possible_truncation,
                reason = "strip positions and opacities far within f32's range"
            )]
            let (start, end, opacity) = (
                (underline.start_px + run_px) as f32,
                (underline.end_px + run_px) as f32,
                underline.opacity as f32,
            );
            if end - start < height {
                continue;
            }
            let bounds = graphene::Rect::new(start, top, end - start, height);
            let [red, green, blue] = *rgb;
            let color = gdk::RGBA::new(
                f32::from(red) / 255.0,
                f32::from(green) / 255.0,
                f32::from(blue) / 255.0,
                UNDERLINE_ALPHA * opacity,
            );
            snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(bounds, height / 2.0));
            snapshot.append_color(&color, &bounds);
            snapshot.pop();
        }
    }

    /// Draws a tab's content, clipped to `bounds` with a faded end when `cut`.
    fn snapshot_content(
        &self,
        snapshot: &gtk4::Snapshot,
        content: &TabContent,
        bounds: &graphene::Rect,
        cut: bool,
    ) {
        if cut {
            snapshot_with_faded_end(snapshot, bounds, || self.snapshot_child(content, snapshot));
        } else {
            self.snapshot_child(content, snapshot);
        }
    }

    /// What `slot`'s tab glow draws at `now`, if it glows.
    fn glow_paint(&self, slot: &Slot, now: FrameTime) -> Option<GlowPaint> {
        let imp = self.imp();
        let glows = imp.glows.borrow();
        let color = slot.project.as_ref().map_or(GlowColor::Neutral, |project| {
            GlowColor::Project(project.rgb)
        });
        imp.glow_look
            .get()
            .paint(color, glows.level(&slot.key, now)?, glows.window_level(now))
    }

    /// Draws a tab's content `shift_px` from its place, faded, and clipped with a faded end below
    /// its minimum, over its glow.
    fn snapshot_tab(
        &self,
        snapshot: &gtk4::Snapshot,
        content: &TabContent,
        place: TabPlace,
        shift_px: f64,
        glow: Option<DrawnGlow>,
    ) {
        let TabPlace {
            x_px,
            width_px,
            shown_px,
            opacity,
        } = place;
        if shown_px <= 0 || opacity <= 0.0 {
            return;
        }
        let shifted = shift_px.abs() >= 0.5;
        if shifted {
            snapshot.save();
            #[expect(
                clippy::cast_possible_truncation,
                reason = "strip positions far within f32's range"
            )]
            snapshot.translate(&graphene::Point::new(shift_px as f32, 0.0));
        }
        let faded = opacity < 1.0;
        if faded {
            snapshot.push_opacity(opacity);
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "widget sizes are far below f32's exact integer range"
        )]
        let bounds = graphene::Rect::new(
            x_px as f32,
            0.0,
            shown_px as f32,
            (self.height() - UNDERLINE_ROOM_PX) as f32,
        );
        let draw_content =
            || self.snapshot_content(snapshot, content, &bounds, shown_px < width_px);
        match glow {
            None => draw_content(),
            Some(DrawnGlow::Beneath(paint)) => {
                paint.snapshot(snapshot, &bounds);
                draw_content();
            }
            // Lightening the tab from above leaves its light text as it is.
            Some(DrawnGlow::OverLifted(paint)) => {
                snapshot.push_blend(gsk::BlendMode::Screen);
                draw_content();
                snapshot.pop();
                paint.snapshot(snapshot, &bounds);
                snapshot.pop();
            }
        }
        if faded {
            snapshot.pop();
        }
        if shifted {
            snapshot.restore();
        }
    }
}

/// Where the strip draws a tab's glow.
#[derive(Clone, Copy)]
enum DrawnGlow {
    /// Beneath the tab's fills and content.
    Beneath(GlowPaint),
    /// Over a tab a drag lifted, whose opaque fill would hide a glow beneath it.
    OverLifted(GlowPaint),
}

/// What showing one entry changed in its slot.
enum EntryChange {
    Unchanged,
    Redrawn,
    Relaid,
}

struct Slot {
    key: TabRowKey,
    content: TabContent,
    project: Option<ProjectUnderline>,
    /// How the tab's run, and the tab within it, slide toward where a drag puts them.
    run_slide: Slide,
    tab_slide: Slide,
}

/// Where each of `slots` stands in its run, leaving tabs included.
fn slot_runs(slots: &[Slot]) -> Vec<ProjectRun> {
    let projects: Vec<Option<&ProjectId>> = slots
        .iter()
        .map(|slot| slot.project.as_ref().map(|underline| &underline.project))
        .collect();
    project_runs(&projects)
}

/// A scroll toward the tab showing `key`, from `from_px` at `started`.
#[derive(Clone)]
struct KeptInView {
    key: TabRowKey,
    from_px: f64,
    started: FrameTime,
}

/// A run's underline in its project's color.
struct DrawnUnderline {
    underline: RunUnderline,
    rgb: [u8; 3],
}

mod imp {
    use std::cell::{Cell, RefCell};

    use gtk4::{glib, prelude::*, subclass::prelude::*};
    use mimux_gui::window_shell::row::TabRowKey;

    use super::{
        super::tab_drag::SettleFrom, DrawnUnderline, KeptInView, Slot, StripHold, TabGlowLook,
        TabGlows, TabMotions, TabPlace, drag::StripDrag,
    };

    #[derive(Default)]
    pub(crate) struct TabStrip {
        /// In the row's order, as `motions` keeps it.
        pub(super) slots: RefCell<Vec<Slot>>,
        pub(super) motions: RefCell<TabMotions<TabRowKey>>,
        pub(super) places: RefCell<Vec<TabPlace>>,
        pub(super) underlines: RefCell<Vec<DrawnUnderline>>,
        pub(super) tick: RefCell<Option<gtk4::TickCallbackId>>,
        pub(super) kept_in_view: RefCell<Option<KeptInView>>,
        /// The tabs' content heights when the strip last held one, which an empty strip keeps so
        /// that the row keeps its height.
        pub(super) content_heights: Cell<(i32, i32)>,
        /// Receives drops, in a strip whose tabs drag.
        pub(super) moved: RefCell<Option<crate::tab_row::TabMoveHandler>>,
        pub(super) drag: RefCell<Option<StripDrag>>,
        /// Where each tab drew as the last drag ended, until the next layout starts its slides.
        pub(super) settle: RefCell<Option<std::collections::HashMap<TabRowKey, SettleFrom>>>,
        /// Whether a slide moved in the last frame.
        pub(super) slid: Cell<bool>,
        /// Whether the pointer moved over the strip since it last left.
        pub(super) hovered: Cell<bool>,
        pub(super) hold: Cell<StripHold>,
        pub(super) glows: RefCell<TabGlows<TabRowKey>>,
        pub(super) glow_look: Cell<TabGlowLook>,
        /// Whether a glow moved in the last frame.
        pub(super) glowed: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TabStrip {
        const NAME: &'static str = "MimuxTabStrip";
        type Type = super::TabStrip;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for TabStrip {
        fn dispose(&self) {
            for slot in self.slots.borrow_mut().drain(..) {
                slot.content.unparent();
            }
        }
    }

    impl WidgetImpl for TabStrip {
        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            self.obj().measure_tabs(orientation)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            self.obj().allocate_tabs(width, height);
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            self.obj().snapshot_tabs(snapshot);
        }

        fn state_flags_changed(&self, previous: &gtk4::StateFlags) {
            self.parent_state_flags_changed(previous);
            self.obj().follow_window_activity();
        }
    }
}
