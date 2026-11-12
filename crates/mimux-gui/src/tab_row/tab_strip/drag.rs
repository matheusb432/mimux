//! Dragging the strip's tabs: a primary-button drag past GTK's drag threshold on a tab of a
//! project moves it, or its run, as [`TabDrag`] decides. The moved tabs draw shifted from their
//! places and on top, the others slide aside, and the strip scrolls while the pointer nears either
//! edge of its page. Release hands the drop to the row as a [`MoveDesktopTabs`]; Esc puts
//! everything back. Either way the tabs slide from where they stood into their places.

use std::collections::HashMap;

use gtk4::{gdk, glib, prelude::*, subclass::prelude::*};
use mimux_gui::window_shell::row::TabRowKey;
use mimux_models::ProjectId;

use super::{
    super::{
        TabMoveHandler,
        tab_drag::{
            DragMode, DragShifts, DragSpan, SettleFrom, Slide, TabDrag, autoscroll_step_px,
            run_firsts,
        },
    },
    TabStrip, slot_runs,
};
use crate::motion::FrameTime;

/// How far inside either edge of the strip's page the pointer scrolls it.
const AUTOSCROLL_ZONE_PX: f64 = 40.0;
/// How far the strip scrolls in a frame with the pointer at the page's edge.
const AUTOSCROLL_STEP_MAX_PX: f64 = 14.0;
/// GTK's drag threshold when its settings are unavailable.
const DRAG_THRESHOLD_DEFAULT_PX: i32 = 8;
const DRAGGED_CLASS: &str = "dragged";
const LIFTED_CLASS: &str = "lifted";

/// A drag in progress.
pub(super) struct StripDrag {
    drag: TabDrag,
    /// The slots' keys as the drag began, which [`TabDrag`]'s indexes name.
    keys: Vec<TabRowKey>,
    /// GTK's drag threshold as the press began.
    threshold_px: f64,
    /// The pointer in the page's pixels, so that scrolling moves it along the strip.
    pointer_page_px: f64,
    /// The order the drag showed the tabs in at the pointer's last move.
    order: Vec<usize>,
    targets: DragShifts,
    /// The Esc handler on the window, while the drag moves tabs.
    escape: Option<(gtk4::EventControllerKey, gtk4::Widget)>,
}

impl TabStrip {
    /// Lets the strip's project tabs move by dragging, handing each drop to `moved`.
    pub(in crate::tab_row) fn enable_drag(&self, moved: TabMoveHandler) {
        self.imp().moved.replace(Some(moved));
        let gesture = gtk4::GestureDrag::builder()
            .button(gdk::BUTTON_PRIMARY)
            .build();
        let strip = self.downgrade();
        gesture.connect_drag_begin(move |_, x, _| {
            if let Some(strip) = strip.upgrade() {
                strip.drag_begin(x);
            }
        });
        let strip = self.downgrade();
        gesture.connect_drag_update(move |gesture, offset_x, _| {
            if let (Some(strip), Some((start_x, _))) = (strip.upgrade(), gesture.start_point()) {
                strip.drag_to(gesture, start_x + offset_x);
            }
        });
        let strip = self.downgrade();
        gesture.connect_drag_end(move |_, _, _| {
            if let Some(strip) = strip.upgrade() {
                strip.drag_end();
            }
        });
        let strip = self.downgrade();
        gesture.connect_cancel(move |_, _| {
            if let Some(strip) = strip.upgrade() {
                strip.end_drag();
            }
        });
        self.add_controller(gesture);
    }

    pub(super) fn is_dragging(&self) -> bool {
        self.imp().drag.borrow().is_some()
    }

    /// A press at `x_px` on a settled strip's project tab may become a drag.
    fn drag_begin(&self, x_px: f64) {
        let imp = self.imp();
        if imp.moved.borrow().is_none()
            || imp.motions.borrow().is_moving()
            || imp.hold.get().is_widening()
            || self.is_dragging()
        {
            return;
        }
        let places = imp.places.borrow();
        let slots = imp.slots.borrow();
        if places.len() != slots.len() {
            return;
        }
        let Some(index) = places.iter().position(|place| {
            f64::from(place.x_px) <= x_px && x_px < f64::from(place.x_px + place.shown_px)
        }) else {
            return;
        };
        let width_px = f64::from(self.width());
        let spans: Vec<DragSpan> = places
            .iter()
            .zip(slots.iter())
            .zip(slot_runs(&slots))
            .enumerate()
            .map(|(tab, ((place, slot), run))| DragSpan {
                start_px: f64::from(place.x_px),
                end_px: places
                    .get(tab + 1)
                    .map_or(width_px, |next| f64::from(next.x_px)),
                run,
                movable: slot.project.is_some() && matches!(slot.key, TabRowKey::Session(_)),
            })
            .collect();
        let Some(drag) = TabDrag::press(spans, index, x_px) else {
            return;
        };
        let keys = slots.iter().map(|slot| slot.key.clone()).collect();
        let tabs = slots.len();
        drop((places, slots));
        imp.drag.replace(Some(StripDrag {
            drag,
            keys,
            threshold_px: drag_threshold_px(),
            pointer_page_px: x_px - self.scroll_value(),
            order: (0..tabs).collect(),
            targets: DragShifts {
                run_px: vec![0.0; tabs],
                tab_px: vec![0.0; tabs],
            },
            escape: None,
        }));
    }

    /// Follows the pointer to `x_px` along the strip: past the threshold the drag claims the
    /// press and starts moving tabs.
    fn drag_to(&self, gesture: &gtk4::GestureDrag, x_px: f64) {
        let started = {
            let mut drag = self.imp().drag.borrow_mut();
            let Some(drag) = drag.as_mut() else {
                return;
            };
            drag.pointer_page_px = x_px - self.scroll_value();
            drag.drag.mode() == DragMode::Pressed
        };
        self.point(x_px);
        if started && self.drag_mode() != Some(DragMode::Pressed) {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            self.start_moving();
        }
    }

    /// Moves the drag's pointer to `x_px` along the strip; when the shown order or the mode
    /// changed, every tab slides on from where it stands toward its new heading. Short of the
    /// drag threshold nothing moves.
    fn point(&self, x_px: f64) {
        let imp = self.imp();
        let mut dragging = imp.drag.borrow_mut();
        let Some(drag) = dragging.as_mut() else {
            return;
        };
        let mode_changed = drag.drag.point(x_px, drag.threshold_px);
        if drag.drag.mode() == DragMode::Pressed {
            return;
        }
        let now = self.now();
        let order = drag.drag.order();
        let targets = drag.drag.shifts();
        if mode_changed || order != drag.order {
            for ((slot, (run_before, tab_before)), (run_after, tab_after)) in imp
                .slots
                .borrow_mut()
                .iter_mut()
                .zip(drag.targets.run_px.iter().zip(&drag.targets.tab_px))
                .zip(targets.run_px.iter().zip(&targets.tab_px))
            {
                slot.run_slide =
                    Slide::toward(run_before + slot.run_slide.offset_px(now), *run_after, now);
                slot.tab_slide =
                    Slide::toward(tab_before + slot.tab_slide.offset_px(now), *tab_after, now);
            }
            drag.order = order;
        }
        drag.targets = targets;
        drop(dragging);
        if mode_changed {
            self.mark_moved_tabs();
        }
        self.queue_draw();
    }

    fn drag_mode(&self) -> Option<DragMode> {
        self.imp()
            .drag
            .borrow()
            .as_ref()
            .map(|drag| drag.drag.mode())
    }

    /// The drag moves tabs from now on: Esc cancels it, and the strip ticks for slides and
    /// scrolling until it ends.
    fn start_moving(&self) {
        let imp = self.imp();
        imp.kept_in_view.replace(None);
        if let Some(root) = self.root() {
            let root: gtk4::Widget = root.upcast();
            let escape = escape_controller(self.downgrade());
            root.add_controller(escape.clone());
            if let Some(drag) = imp.drag.borrow_mut().as_mut() {
                drag.escape = Some((escape, root));
            }
        }
        self.tick_while_needed();
    }

    /// Marks the dragged tab, or in rail mode its lifted run, for their look.
    fn mark_moved_tabs(&self) {
        let imp = self.imp();
        let drag = imp.drag.borrow();
        let moved = drag.as_ref().map(|drag| {
            let (first, last) = drag.drag.run();
            (drag.drag.mode(), drag.drag.tab(), first..=last)
        });
        for (index, slot) in imp.slots.borrow().iter().enumerate() {
            let (dragged, lifted) = match &moved {
                Some((DragMode::Tab, tab, _)) => (index == *tab, false),
                Some((DragMode::Rail, _, run)) => (false, run.contains(&index)),
                Some((DragMode::Pressed, _, _)) | None => (false, false),
            };
            crate::widget_parts::set_class(&slot.content, DRAGGED_CLASS, dragged);
            crate::widget_parts::set_class(&slot.content, LIFTED_CLASS, lifted);
        }
    }

    /// Lets go: a drop that moved tabs reaches the row after the tabs start sliding into place.
    fn drag_end(&self) {
        let dropped = self.imp().drag.borrow().as_ref().and_then(|drag| {
            let dropped = drag.drag.release()?;
            dropped.desktop_move(&drag.keys, &self.projects_of(&drag.keys), drag.drag.tab())
        });
        self.end_drag();
        let moved = self.imp().moved.borrow().clone();
        if let (Some(dropped), Some(moved)) = (dropped, moved) {
            moved(dropped);
        }
    }

    /// Ends the drag without a drop once the row's tabs differ from `keys`.
    pub(super) fn follow_row_while_dragging(&self, keys: &[TabRowKey]) {
        let changed = self
            .imp()
            .drag
            .borrow()
            .as_ref()
            .is_some_and(|drag| drag.keys != keys);
        if changed {
            self.end_drag();
        }
    }

    /// The projects of the slots showing `keys`, in their order.
    fn projects_of(&self, keys: &[TabRowKey]) -> Vec<Option<ProjectId>> {
        let slots = self.imp().slots.borrow();
        keys.iter()
            .map(|key| {
                let slot = slots.iter().find(|slot| slot.key == *key)?;
                Some(slot.project.as_ref()?.project.clone())
            })
            .collect()
    }

    /// Ends the drag without a drop, as Esc, a cancelled press, or a changed row does; every tab
    /// a moving drag shifted slides from where it drew into its place.
    pub(super) fn end_drag(&self) {
        let imp = self.imp();
        let Some(mut drag) = imp.drag.take() else {
            return;
        };
        if let Some((escape, root)) = drag.escape.take() {
            root.remove_controller(&escape);
        }
        // A press short of the threshold moved nothing.
        if drag.drag.mode() != DragMode::Pressed {
            self.settle_after(&drag);
        }
        if !imp.hovered.get() {
            self.release_hold();
        }
    }

    /// Notes where each tab drew as `drag` ended, so the next layout slides it from there into
    /// its place.
    fn settle_after(&self, drag: &StripDrag) {
        let imp = self.imp();
        let now = self.now();
        let settle = {
            let places = imp.places.borrow();
            let mut slots = imp.slots.borrow_mut();
            let starts_px: Vec<f64> = places.iter().map(|place| f64::from(place.x_px)).collect();
            let shifts: Vec<(f64, f64)> = slots
                .iter()
                .enumerate()
                .map(|(index, slot)| {
                    let target = |shifts: &[f64]| shifts.get(index).copied().unwrap_or_default();
                    (
                        target(&drag.targets.run_px) + slot.run_slide.offset_px(now),
                        target(&drag.targets.tab_px) + slot.tab_slide.offset_px(now),
                    )
                })
                .collect();
            let from = SettleFrom::each(&starts_px, &slot_runs(&slots), &shifts);
            for slot in slots.iter_mut() {
                slot.run_slide = Slide::SETTLED;
                slot.tab_slide = Slide::SETTLED;
            }
            slots
                .iter()
                .map(|slot| slot.key.clone())
                .zip(from)
                .collect::<HashMap<_, _>>()
        };
        imp.settle.replace(Some(settle));
        self.mark_moved_tabs();
        self.queue_allocate();
        self.tick_while_needed();
    }

    /// Starts each tab's slides from where it drew as the drag ended into its place now.
    pub(super) fn settle_slides(&self, now: FrameTime) {
        let imp = self.imp();
        let Some(settle) = imp.settle.take() else {
            return;
        };
        let places = imp.places.borrow();
        let mut slots = imp.slots.borrow_mut();
        let firsts = run_firsts(&slot_runs(&slots));
        for ((slot, place), first) in slots.iter_mut().zip(places.iter()).zip(firsts) {
            let (Some(from), Some(first)) = (settle.get(&slot.key), places.get(first)) else {
                continue;
            };
            (slot.run_slide, slot.tab_slide) =
                from.slides(f64::from(first.x_px), f64::from(place.x_px), now);
        }
    }

    /// How far tab `index` draws from its place at `now`: its run's part, which the run's
    /// underline follows, and its own.
    pub(super) fn shift_px(&self, index: usize, now: FrameTime) -> (f64, f64) {
        let imp = self.imp();
        let slots = imp.slots.borrow();
        let Some(slot) = slots.get(index) else {
            return (0.0, 0.0);
        };
        let drag = imp.drag.borrow();
        let (run_target, tab_target) = drag.as_ref().map_or((0.0, 0.0), |drag| {
            (
                drag.targets.run_px.get(index).copied().unwrap_or_default(),
                drag.targets.tab_px.get(index).copied().unwrap_or_default(),
            )
        });
        (
            run_target + slot.run_slide.offset_px(now),
            tab_target + slot.tab_slide.offset_px(now),
        )
    }

    /// The tabs drawn last, over the others: the dragged tab, or its lifted run.
    pub(super) fn drawn_on_top(&self) -> Option<std::ops::RangeInclusive<usize>> {
        let drag = self.imp().drag.borrow();
        let drag = drag.as_ref()?;
        match drag.drag.mode() {
            DragMode::Pressed => None,
            DragMode::Tab => Some(drag.drag.tab()..=drag.drag.tab()),
            DragMode::Rail => {
                let (first, last) = drag.drag.run();
                Some(first..=last)
            }
        }
    }

    pub(super) fn slides_moving(&self, now: FrameTime) -> bool {
        self.imp()
            .slots
            .borrow()
            .iter()
            .any(|slot| slot.run_slide.is_moving(now) || slot.tab_slide.is_moving(now))
    }

    /// Scrolls the strip while a drag's pointer stands near either edge of its page, moving the
    /// pointer along the strip with it.
    pub(super) fn autoscroll(&self) {
        let pointer_page_px = {
            let drag = self.imp().drag.borrow();
            match drag.as_ref() {
                Some(drag) if drag.drag.mode() != DragMode::Pressed => drag.pointer_page_px,
                Some(_) | None => return,
            }
        };
        let (Some(adjustment), Some(page)) = (self.scroll_adjustment(), self.parent()) else {
            return;
        };
        let page_px = f64::from(page.width());
        let step_px =
            autoscroll_step_px(pointer_page_px, AUTOSCROLL_ZONE_PX, AUTOSCROLL_STEP_MAX_PX)
                .min(page_px / 2.0);
        let back_px = autoscroll_step_px(
            page_px - pointer_page_px,
            AUTOSCROLL_ZONE_PX,
            AUTOSCROLL_STEP_MAX_PX,
        )
        .min(page_px / 2.0);
        let from_px = adjustment.value();
        let to_px = (from_px - step_px + back_px).clamp(
            adjustment.lower(),
            adjustment.upper() - adjustment.page_size(),
        );
        if (to_px - from_px).abs() < 0.5 {
            return;
        }
        adjustment.set_value(to_px);
        self.point(pointer_page_px + to_px);
    }

    fn scroll_value(&self) -> f64 {
        self.scroll_adjustment()
            .map_or(0.0, |adjustment| adjustment.value())
    }
}

/// Ends the drag without a drop on Esc, before the window's keybindings and terminal see it.
fn escape_controller(strip: glib::WeakRef<TabStrip>) -> gtk4::EventControllerKey {
    let escape = gtk4::EventControllerKey::new();
    escape.set_propagation_phase(gtk4::PropagationPhase::Capture);
    escape.connect_key_pressed(move |_, key, _, _| escape_pressed(&strip, key));
    escape
}

fn escape_pressed(strip: &glib::WeakRef<TabStrip>, key: gdk::Key) -> glib::Propagation {
    if key != gdk::Key::Escape {
        return glib::Propagation::Proceed;
    }
    if let Some(strip) = strip.upgrade() {
        strip.end_drag();
    }
    glib::Propagation::Stop
}

fn drag_threshold_px() -> f64 {
    f64::from(
        gtk4::Settings::default().map_or(DRAG_THRESHOLD_DEFAULT_PX, |settings| {
            settings.gtk_dnd_drag_threshold()
        }),
    )
}
