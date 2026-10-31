//! The tab row's tabs, those leaving among them: lays each tab's content out where
//! [`TabMotions`] says it stands, fades and clips it while it moves, and draws each project run's
//! underline beneath, as [`strip_layout`](super::strip_layout) places them. One tick callback
//! runs while a tab moves or the row scrolls to a newly shown tab, and none while the row rests.

use gtk4::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};
use mimux_gui::window_shell::row::{TabRowKey, project_runs};
use mimux_models::ProjectId;

use super::{
    strip_layout::{self, RunUnderline, StripTab, TabPlace},
    tab_content::{TabContent, snapshot_with_faded_end},
    tab_motion::{FrameTime, MotionClock, StandingTab, TabMotions},
};
use crate::motion;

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
        glib::Object::new()
    }

    /// Shows `entries`, the row's live tabs in order: a new tab grows in, a missing one shrinks
    /// out where it stood, and a tab whose key comes back with another content keeps its place
    /// with the new content.
    pub(super) fn show(&self, entries: Vec<StripEntry>) {
        let imp = self.imp();
        let keys: Vec<TabRowKey> = entries.iter().map(|entry| entry.key.clone()).collect();
        let change = imp.motions.borrow_mut().follow(&keys, self.motion_clock());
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
            self.queue_draw();
        }
        if imp.motions.borrow().is_moving() {
            self.tick_while_needed();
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
        let Some(adjustment) = self.scroll_adjustment() else {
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
        match self.frame_clock() {
            Some(clock) if motion::animates(self.upcast_ref()) => {
                MotionClock::Animated(FrameTime::from_us(clock.frame_time()))
            }
            Some(_) | None => MotionClock::Instant,
        }
    }

    /// The frame clock's time; without a clock, the time when every motion ended.
    fn now(&self) -> FrameTime {
        self.frame_clock().map_or(FrameTime::SETTLED, |clock| {
            FrameTime::from_us(clock.frame_time())
        })
    }

    fn remove_reaped(&self, reaped: &[TabRowKey]) {
        if reaped.is_empty() {
            return;
        }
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
        let keeping_in_view = self.scroll_kept_into_view(now);
        if imp.motions.borrow().is_moving() || keeping_in_view {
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
        let progress = now.progress_since(kept.started, motion::OPEN_DURATION_MS * 1000);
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
        let (places, _) = strip_layout::lay_out(&tabs, width_px);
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
        let projects: Vec<Option<&ProjectId>> = slots
            .iter()
            .map(|slot| slot.project.as_ref().map(|underline| &underline.project))
            .collect();
        let motions = imp.motions.borrow();
        slots
            .iter()
            .zip(motions.standing(now))
            .zip(project_runs(&projects))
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
        let tabs = self.strip_tabs(self.now());
        let (places, underlines) = strip_layout::lay_out(&tabs, width);
        let content_height = (height - UNDERLINE_ROOM_PX).max(0);
        for (slot, place) in imp.slots.borrow_mut().iter_mut().zip(&places) {
            slot.content.size_allocate(
                &gtk4::Allocation::new(place.x_px, 0, place.width_px, content_height),
                -1,
            );
        }
        imp.places.replace(places);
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
        for (slot, place) in imp.slots.borrow().iter().zip(imp.places.borrow().iter()) {
            self.snapshot_tab(snapshot, &slot.content, *place);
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
            #[expect(
                clippy::cast_possible_truncation,
                reason = "strip positions and opacities far within f32's range"
            )]
            let (start, end, opacity) = (
                underline.start_px as f32,
                underline.end_px as f32,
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

    /// Draws a tab's content faded, and clipped with a faded end below its minimum.
    fn snapshot_tab(&self, snapshot: &gtk4::Snapshot, content: &TabContent, place: TabPlace) {
        let TabPlace {
            x_px,
            width_px,
            shown_px,
            opacity,
        } = place;
        if shown_px <= 0 || opacity <= 0.0 {
            return;
        }
        let faded = opacity < 1.0;
        if faded {
            snapshot.push_opacity(opacity);
        }
        if shown_px < width_px {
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
            snapshot_with_faded_end(snapshot, &bounds, || self.snapshot_child(content, snapshot));
        } else {
            self.snapshot_child(content, snapshot);
        }
        if faded {
            snapshot.pop();
        }
    }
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

    use super::{DrawnUnderline, KeptInView, Slot, TabMotions, TabPlace};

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
    }
}
