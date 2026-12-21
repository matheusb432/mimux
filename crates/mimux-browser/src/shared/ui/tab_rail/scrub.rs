use leptos::{
    html,
    leptos_dom::helpers::{
        AnimationFrameRequestHandle, request_animation_frame, request_animation_frame_with_handle,
    },
    prelude::*,
};
use leptos_use_event_listener::use_event_listener;
use wasm_bindgen::JsCast;

use super::{TabScroll, scroll_active_tab_into_view};
use crate::shared::{
    sequence::{SequenceDirection, nearest_available},
    ui::drag_click_guard::{DragClickGuard, drag_threshold_reached},
};

const TAB_RAIL_PENDING_INDICATOR_OPACITY_MAX: f64 = 0.55;
/// Keeps drag progress finite when slot centers coincide.
const TAB_RAIL_SLOT_SPACING_PX_MIN: f64 = 1.0;

#[derive(Clone, Copy)]
struct RailPointer {
    id: i32,
    x: i32,
    y: i32,
}

/// One pointer's press, horizontal drag, and release on the rail.
#[derive(Clone, Copy)]
struct RailGesture {
    scrub: TabRailScrub,
    pointer: StoredValue<Option<RailPointer>>,
    click_guard: DragClickGuard,
    on_change: Option<Callback<usize>>,
}

/// One mounted item of a centered rail.
#[derive(Clone)]
struct RailItemRegistration {
    key: u64,
    node: NodeRef<html::Div>,
    available: Signal<bool>,
    default_target: Option<String>,
}

/// The rail scroll position that centers an item, and whether drags may select it.
#[derive(Clone, Copy)]
struct RailSlot {
    center_px: f64,
    available: bool,
}

/// DOM handles that paint drag feedback onto one rail item.
struct RailItem {
    item: NodeRef<html::Div>,
    node: web_sys::HtmlElement,
    indicator: Option<web_sys::HtmlElement>,
    targets: Vec<(String, web_sys::Element)>,
    default_target: Option<web_sys::Element>,
}

struct Drag {
    /// Slots in rail order, parallel to `items`.
    slots: Vec<RailSlot>,
    items: Vec<RailItem>,
    origin: f64,
    position: f64,
    pending: Option<usize>,
    segment: Option<web_sys::Element>,
    progress: f64,
    painted: Option<usize>,
}

/// Shares rail-only gesture feedback with content surfaces without activating their targets.
#[derive(Clone, Copy)]
pub(crate) struct TabRailScrub {
    pub(super) scrolling: NodeRef<html::Div>,
    pub(super) active_item: RwSignal<Option<NodeRef<html::Div>>>,
    pub(super) swipe_preview_enabled: Signal<bool>,
    registrations: StoredValue<Vec<RailItemRegistration>>,
    registration_key_next: StoredValue<u64>,
    drag: StoredValue<Option<Drag>, LocalStorage>,
    frame: StoredValue<Option<AnimationFrameRequestHandle>, LocalStorage>,
    wheel_active: StoredValue<bool>,
}

impl TabRailScrub {
    pub(crate) fn new() -> Self {
        Self::with_swipe_preview(Signal::derive(|| true))
    }

    pub(crate) fn with_swipe_preview(swipe_preview_enabled: Signal<bool>) -> Self {
        Self {
            scrolling: NodeRef::new(),
            active_item: RwSignal::new(None),
            swipe_preview_enabled,
            registrations: StoredValue::new(Vec::new()),
            registration_key_next: StoredValue::new(0),
            drag: StoredValue::new_local(None),
            frame: StoredValue::new_local(None),
            wheel_active: StoredValue::new(false),
        }
    }

    pub(crate) fn is_dragging(self) -> bool {
        self.drag.try_with_value(Option::is_some).unwrap_or(false)
    }

    pub(crate) fn swipe_preview_enabled(self) -> bool {
        self.swipe_preview_enabled.get_untracked()
    }

    /// Makes an item a drag target until the calling owner is disposed.
    pub(super) fn register_item(
        self,
        node: NodeRef<html::Div>,
        available: Signal<bool>,
        default_target: Option<String>,
    ) {
        let key = self.registration_key_next.get_value();
        self.registration_key_next.set_value(key.wrapping_add(1));
        self.registrations.update_value(|registrations| {
            registrations.push(RailItemRegistration {
                key,
                node,
                available,
                default_target,
            });
        });
        on_cleanup(move || {
            self.registrations.try_update_value(|registrations| {
                registrations.retain(|registration| registration.key != key);
            });
        });
    }

    pub(crate) fn begin(self) {
        self.clear();
        let Some(rail) = self.scrolling.get_untracked() else {
            return;
        };
        let bounds = rail.get_bounding_client_rect();
        let origin = f64::from(rail.scroll_left());
        let center = bounds.left() + bounds.width() / 2.0;
        let mut measured = self.registrations.with_value(|registrations| {
            registrations
                .iter()
                .filter_map(|registration| RailItem::measure(registration, origin, center))
                .collect::<Vec<_>>()
        });
        // Keyed rows can move without remounting, so rail order comes from geometry.
        measured.sort_by(|(left, _), (right, _)| left.center_px.total_cmp(&right.center_px));
        let (slots, items) = measured.into_iter().unzip();
        // Stop an earlier smooth recenter before taking over with pointer coordinates.
        rail.set_scroll_left(rail.scroll_left());
        self.drag.set_value(Some(Drag {
            slots,
            items,
            origin,
            position: origin,
            pending: None,
            segment: None,
            progress: 0.0,
            painted: None,
        }));
    }

    /// Moves toward a named marker within a tab, including sub-tab indicators.
    pub(crate) fn preview(self, target: &str, progress: f64) {
        self.drag.update_value(|drag| {
            let Some(drag) = drag else { return };
            drag.preview(target, progress);
        });
        self.request_frame();
    }

    fn track(self, displacement: f64) {
        self.drag.update_value(|drag| {
            let Some(drag) = drag else { return };
            drag.track(displacement);
        });
        self.request_frame();
    }

    fn request_frame(self) {
        if self.frame.with_value(Option::is_some) {
            return;
        }
        self.frame.set_value(
            request_animation_frame_with_handle(move || {
                self.frame.set_value(None);
                self.paint();
            })
            .ok(),
        );
    }

    fn paint(self) {
        let Some(rail) = self.scrolling.get_untracked() else {
            return;
        };
        self.drag.update_value(|drag| {
            let Some(drag) = drag else { return };
            drag.paint(&rail);
        });
    }

    pub(crate) fn finish(self) {
        self.settle(None);
    }

    // Navigation may update the active tab after the next frame.
    pub(crate) fn commit(self) -> Option<usize> {
        let pending = self.drag.with_value(|drag| {
            let drag = drag.as_ref()?;
            let index = drag.pending?;
            Some((index, drag.items.get(index)?.item))
        });
        self.settle(pending.map(|(_, item)| item));
        pending.map(|(index, _)| index)
    }

    fn settle(self, destination: Option<NodeRef<html::Div>>) {
        self.clear();
        request_animation_frame(move || {
            if !self.is_dragging()
                && let Some(item) =
                    destination.or_else(|| self.active_item.try_get_untracked().flatten())
            {
                scroll_active_tab_into_view(item, TabScroll::Settle);
            }
        });
    }

    fn clear(self) {
        if let Some(rail) = self.scrolling.get_untracked() {
            let _ = rail.remove_attribute("data-scrubbing");
        }
        if let Some(Some(frame)) = self.frame.try_update_value(Option::take) {
            frame.cancel();
        }
        if let Some(Some(drag)) = self.drag.try_update_value(Option::take) {
            for item in drag.items {
                let _ = item.node.remove_attribute("data-pending");
                clear_indicator(item.indicator.as_ref());
            }
            if let Some(segment) = drag.segment {
                clear_marker(&segment);
            }
        }
        self.wheel_active.try_update_value(|active| *active = false);
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn wheel(self, delta: f64) {
        if self.is_dragging() && !self.wheel_active.get_value() {
            return;
        }
        if !self.is_dragging() {
            self.begin();
        }
        self.wheel_active.set_value(true);
        let displacement = self.drag.with_value(|drag| {
            drag.as_ref()
                .map_or(0.0, |drag| drag.origin - drag.position - delta)
        });
        self.track(displacement);
    }

    pub(super) fn install(self, on_change: Option<Callback<usize>>) {
        self.active_item.set(None);
        let gesture = RailGesture {
            scrub: self,
            pointer: StoredValue::new(None),
            click_guard: DragClickGuard::install(self.scrolling),
            on_change,
        };
        let _ = use_event_listener(self.scrolling, leptos::ev::pointerdown, move |event| {
            gesture.press(&event);
        });
        let _ = use_event_listener(self.scrolling, leptos::ev::pointermove, move |event| {
            gesture.drag(&event);
        });
        let _ = use_event_listener(window(), leptos::ev::pointerup, move |event| {
            gesture.release(&event);
        });
        let _ = use_event_listener(window(), leptos::ev::pointercancel, move |_| {
            gesture.cancel();
        });
        let _ = use_event_listener(
            self.scrolling,
            leptos::ev::lostpointercapture,
            move |event| {
                if event.target() == event.current_target() && gesture.is_pressed() {
                    gesture.cancel();
                }
            },
        );
        let _ = use_event_listener(window(), leptos::ev::blur, move |_| gesture.cancel());
        let _ = use_event_listener(window(), leptos::ev::resize, move |_| gesture.cancel());
        let _ = use_event_listener(
            self.scrolling,
            leptos::ev::Custom::<web_sys::Event>::new("scrollend"),
            move |_| {
                if self.wheel_active.get_value() && !gesture.is_pressed() {
                    gesture.commit();
                }
            },
        );
        on_cleanup(move || self.clear());
    }
}

impl RailGesture {
    fn is_pressed(self) -> bool {
        self.pointer.with_value(Option::is_some)
    }

    fn press(self, event: &web_sys::PointerEvent) {
        if !event.is_primary() || event.button() != 0 {
            return;
        }
        self.click_guard.reset();
        if !self.scrub.swipe_preview_enabled() {
            self.pointer.set_value(None);
            self.scrub.clear();
            return;
        }
        self.scrub.begin();
        self.pointer.set_value(Some(RailPointer {
            id: event.pointer_id(),
            x: event.client_x(),
            y: event.client_y(),
        }));
    }

    fn drag(self, event: &web_sys::PointerEvent) {
        let Some(start) = self.pressed_pointer(event) else {
            return;
        };
        let dx = event.client_x() - start.x;
        let dy = event.client_y() - start.y;
        if self.click_guard.is_dragged() || self.claim(start, dx, dy) {
            self.scrub.track(f64::from(dx));
        }
    }

    /// Claims a horizontal drag once the pointer passes the threshold and
    /// hands a vertical one back to page scrolling.
    fn claim(self, start: RailPointer, dx: i32, dy: i32) -> bool {
        if !drag_threshold_reached(dx, dy) {
            return false;
        }
        if dy.abs() >= dx.abs() {
            self.pointer.set_value(None);
            self.scrub.finish();
            return false;
        }
        self.click_guard.mark_dragged();
        if let Some(rail) = self.scrub.scrolling.get_untracked() {
            let _ = rail.set_pointer_capture(start.id);
        }
        true
    }

    fn release(self, event: &web_sys::PointerEvent) {
        let Some(start) = self.pressed_pointer(event) else {
            return;
        };
        self.pointer.set_value(None);
        if self.click_guard.is_dragged() {
            self.scrub.track(f64::from(event.client_x() - start.x));
            self.commit();
        } else {
            self.scrub.clear();
        }
    }

    /// Returns the pressed pointer when `event` comes from it.
    fn pressed_pointer(self, event: &web_sys::PointerEvent) -> Option<RailPointer> {
        self.pointer
            .get_value()
            .filter(|start| start.id == event.pointer_id())
    }

    fn commit(self) {
        if let Some(index) = self.scrub.commit()
            && let Some(on_change) = self.on_change
        {
            on_change.run(index);
        }
    }

    fn cancel(self) {
        let previewing = self.is_pressed();
        self.pointer.set_value(None);
        if previewing {
            self.scrub.finish();
        }
    }
}

fn clear_marker(marker: &web_sys::Element) {
    let _ = marker.remove_attribute("data-pending");
    if let Some(marker) = marker.dyn_ref::<web_sys::HtmlElement>() {
        let _ = marker.style().remove_property("opacity");
    }
}

fn clear_indicator(indicator: Option<&web_sys::HtmlElement>) {
    let Some(indicator) = indicator else { return };
    let _ = indicator.style().remove_property("opacity");
}

fn tab_rail_pending_indicator_opacity(progress: f64) -> f64 {
    progress.clamp(0.0, 1.0) * TAB_RAIL_PENDING_INDICATOR_OPACITY_MAX
}

/// Returns the slot a drag at `position_px` previews.
///
/// The nearest slot wins when available; otherwise the drag continues to the nearest
/// available slot in its direction from `origin_px`.
fn tab_rail_drag_target(slots: &[RailSlot], origin_px: f64, position_px: f64) -> Option<usize> {
    let (nearest, slot) = slots.iter().enumerate().min_by(|(_, left), (_, right)| {
        (left.center_px - position_px)
            .abs()
            .total_cmp(&(right.center_px - position_px).abs())
    })?;
    if slot.available {
        return Some(nearest);
    }
    let direction = if position_px < origin_px {
        SequenceDirection::Previous
    } else {
        SequenceDirection::Next
    };
    nearest_available(slots, nearest, direction, |slot| slot.available)
}

/// Returns preview progress toward `target`: 1 at its center, falling linearly to 0 at
/// one slot spacing away, or at the drag origin when that is farther.
fn tab_rail_drag_progress(
    slots: &[RailSlot],
    origin_px: f64,
    position_px: f64,
    target: usize,
) -> f64 {
    let Some(target_center_px) = slots.get(target).map(|slot| slot.center_px) else {
        return 0.0;
    };
    let slot_spacing_px = match slots {
        [first, second, ..] => second.center_px - first.center_px,
        _ => 0.0,
    };
    let progress_span_px = slot_spacing_px
        .max((target_center_px - origin_px).abs())
        .max(TAB_RAIL_SLOT_SPACING_PX_MIN);
    (1.0 - (target_center_px - position_px).abs() / progress_span_px).clamp(0.0, 1.0)
}

impl Drag {
    fn set_segment(&mut self, segment: Option<web_sys::Element>) {
        if self.segment == segment {
            return;
        }
        if let Some(previous) = self.segment.take() {
            clear_marker(&previous);
        }
        self.segment = segment;
    }

    fn preview(&mut self, target: &str, progress: f64) {
        let found = self.items.iter().enumerate().find_map(|(index, item)| {
            item.targets
                .iter()
                .find(|(name, _)| name == target)
                .map(|(_, marker)| (index, marker.clone()))
        });
        let progress = progress.clamp(0.0, 1.0);
        self.position = found.as_ref().map_or(self.origin, |(index, _)| {
            self.origin + (self.slots[*index].center_px - self.origin) * progress
        });
        self.pending = found.as_ref().map(|(index, _)| *index);
        self.set_segment(found.map(|(_, marker)| marker));
        self.progress = progress;
    }

    fn track(&mut self, displacement: f64) {
        let position_max = self
            .slots
            .last()
            .map_or(0.0, |slot| slot.center_px.max(0.0));
        self.position = (self.origin - displacement).clamp(0.0, position_max);
        self.pending = tab_rail_drag_target(&self.slots, self.origin, self.position);
        self.progress = self.pending.map_or(0.0, |index| {
            tab_rail_drag_progress(&self.slots, self.origin, self.position, index)
        });
        let segment = self
            .pending
            .and_then(|index| self.items[index].default_target.clone());
        self.set_segment(segment);
    }

    fn paint(&mut self, rail: &web_sys::HtmlElement) {
        if self.pending.is_some() {
            let _ = rail.set_attribute("data-scrubbing", "true");
        } else {
            let _ = rail.remove_attribute("data-scrubbing");
        }
        rail.scroll_to_with_x_and_y(self.position, 0.0);
        let pending_indicator_opacity =
            tab_rail_pending_indicator_opacity(self.progress).to_string();
        if self.painted != self.pending {
            if let Some(previous) = self.painted {
                let item = &self.items[previous];
                let _ = item.node.remove_attribute("data-pending");
                clear_indicator(item.indicator.as_ref());
            }
            self.painted = self.pending;
        }
        if let Some(index) = self.pending {
            let item = &self.items[index];
            let _ = item.node.set_attribute("data-pending", "true");
            if let Some(indicator) = &item.indicator {
                let _ = indicator
                    .style()
                    .set_property("opacity", &pending_indicator_opacity);
            }
        }
        if let Some(segment) = &self.segment {
            let _ = segment.set_attribute("data-pending", "true");
            if segment.get_attribute("data-selected").as_deref() != Some("true")
                && let Some(segment) = segment.dyn_ref::<web_sys::HtmlElement>()
            {
                let _ = segment
                    .style()
                    .set_property("opacity", &pending_indicator_opacity);
            }
        }
    }
}

impl RailItem {
    fn measure(
        registration: &RailItemRegistration,
        origin: f64,
        center: f64,
    ) -> Option<(RailSlot, Self)> {
        let node = web_sys::HtmlElement::from(registration.node.get_untracked()?);
        let indicator = node
            .query_selector(".ui-tab-rail-pending-indicator")
            .ok()
            .flatten()
            .and_then(|indicator| indicator.dyn_into::<web_sys::HtmlElement>().ok());
        let nodes = node.query_selector_all("[data-rail-target]").ok()?;
        let targets = (0..nodes.length())
            .filter_map(|index| {
                let marker = nodes.item(index)?.dyn_into::<web_sys::Element>().ok()?;
                Some((marker.get_attribute("data-rail-target")?, marker))
            })
            .collect::<Vec<_>>();
        let default_target = registration.default_target.as_ref().and_then(|name| {
            targets
                .iter()
                .find(|(target, _)| target == name)
                .map(|(_, marker)| marker.clone())
        });
        let rect = node.get_bounding_client_rect();
        let slot = RailSlot {
            center_px: origin + rect.left() + rect.width() / 2.0 - center,
            available: registration.available.get_untracked(),
        };
        Some((
            slot,
            Self {
                item: registration.node,
                node,
                indicator,
                targets,
                default_target,
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        RailSlot, tab_rail_drag_progress, tab_rail_drag_target, tab_rail_pending_indicator_opacity,
    };

    fn slots(availability: &[bool]) -> Vec<RailSlot> {
        availability
            .iter()
            .zip([0.0, 100.0, 200.0, 300.0, 400.0])
            .map(|(&available, center_px)| RailSlot {
                center_px,
                available,
            })
            .collect()
    }

    #[test]
    fn pending_indicator_opacity_tracks_clamped_progress_linearly() {
        for (progress, expected) in [
            (-1.0, 0.0),
            (0.0, 0.0),
            (0.5, 0.275),
            (1.0, 0.55),
            (2.0, 0.55),
        ] {
            let actual = tab_rail_pending_indicator_opacity(progress);
            assert!((actual - expected).abs() < f64::EPSILON);
        }
    }

    #[test]
    fn drag_targets_the_nearest_available_slot() {
        let slots = slots(&[true, true, true]);

        assert_eq!(tab_rail_drag_target(&slots, 100.0, 140.0), Some(1));
        assert_eq!(tab_rail_drag_target(&slots, 100.0, 160.0), Some(2));
        assert_eq!(tab_rail_drag_target(&[], 0.0, 0.0), None);
    }

    #[test]
    fn drag_skips_unavailable_slots_in_its_direction() {
        let gap = slots(&[true, false, false, true, true]);
        let dead_end = slots(&[false, false, true]);

        assert_eq!(tab_rail_drag_target(&gap, 400.0, 220.0), Some(0));
        assert_eq!(tab_rail_drag_target(&gap, 0.0, 180.0), Some(3));
        assert_eq!(tab_rail_drag_target(&dead_end, 200.0, 10.0), None);
    }

    #[test]
    fn drag_progress_falls_linearly_across_the_farther_span() {
        let slots = slots(&[true, true, true, true]);

        assert!((tab_rail_drag_progress(&slots, 0.0, 100.0, 1) - 1.0).abs() < f64::EPSILON);
        assert!((tab_rail_drag_progress(&slots, 0.0, 50.0, 1) - 0.5).abs() < f64::EPSILON);
        assert!((tab_rail_drag_progress(&slots, 0.0, 150.0, 3) - 0.5).abs() < f64::EPSILON);
        assert!(tab_rail_drag_progress(&slots, 0.0, 400.0, 1).abs() < f64::EPSILON);
        assert!(tab_rail_drag_progress(&slots, 0.0, 0.0, 9).abs() < f64::EPSILON);
    }
}
