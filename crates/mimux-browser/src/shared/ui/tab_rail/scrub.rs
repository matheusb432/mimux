use leptos::{
    html,
    leptos_dom::helpers::{
        AnimationFrameRequestHandle, request_animation_frame, request_animation_frame_with_handle,
    },
    prelude::*,
};
#[cfg(target_arch = "wasm32")]
use leptos_use::{UseEventListenerOptions, use_event_listener, use_event_listener_with_options};
use wasm_bindgen::JsCast;

use super::{TabRailPresentation, scroll_active_tab_into_view};

const TAB_RAIL_PENDING_INDICATOR_OPACITY_MAX: f64 = 0.55;

struct RailItem {
    node: web_sys::HtmlElement,
    indicator: Option<web_sys::HtmlElement>,
    center: f64,
    targets: Vec<(String, web_sys::Element)>,
    #[cfg(target_arch = "wasm32")]
    default_target: Option<web_sys::Element>,
}

struct Drag {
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
    drag: StoredValue<Option<Drag>, LocalStorage>,
    frame: StoredValue<Option<AnimationFrameRequestHandle>, LocalStorage>,
    wheel_active: StoredValue<bool>,
}

impl TabRailScrub {
    pub(crate) fn new() -> Self {
        Self {
            scrolling: NodeRef::new(),
            active_item: RwSignal::new(None),
            drag: StoredValue::new_local(None),
            frame: StoredValue::new_local(None),
            wheel_active: StoredValue::new(false),
        }
    }

    pub(crate) fn is_dragging(self) -> bool {
        self.drag.try_with_value(Option::is_some).unwrap_or(false)
    }

    pub(crate) fn begin(self) {
        self.clear();
        let Some(rail) = self.scrolling.get_untracked() else {
            return;
        };
        let bounds = rail.get_bounding_client_rect();
        let origin = f64::from(rail.scroll_left());
        let Ok(nodes) = rail.query_selector_all(":scope > .ui-tab-rail-item") else {
            return;
        };
        let center = bounds.left() + bounds.width() / 2.0;
        let items = (0..nodes.length())
            .filter_map(|index| RailItem::read(nodes.item(index)?, origin, center))
            .collect();
        // Stop an earlier smooth recenter before taking over with pointer coordinates.
        rail.set_scroll_left(rail.scroll_left());
        self.drag.set_value(Some(Drag {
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

    #[cfg(target_arch = "wasm32")]
    fn track(self, displacement: f64) {
        self.drag.update_value(|drag| {
            let Some(drag) = drag else { return };
            let max = drag.items.last().map_or(0.0, |item| item.center.max(0.0));
            drag.position = (drag.origin - displacement).clamp(0.0, max);
            drag.pending = drag
                .items
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| {
                    (a.center - drag.position)
                        .abs()
                        .total_cmp(&(b.center - drag.position).abs())
                })
                .map(|(index, _)| index);
            drag.progress = drag.pending.map_or(0.0, |index| {
                let item = &drag.items[index];
                let width = if drag.items.len() > 1 {
                    drag.items[1].center - drag.items[0].center
                } else {
                    1.0
                };
                (1.0 - (item.center - drag.position).abs() / width).clamp(0.0, 1.0)
            });
            let segment = drag
                .pending
                .and_then(|index| drag.items[index].default_target.clone());
            drag.set_segment(segment);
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
        self.clear();
        request_animation_frame(move || {
            if !self.is_dragging()
                && let Some(Some(item)) = self.active_item.try_get_untracked()
            {
                scroll_active_tab_into_view(item, TabRailPresentation::Centered);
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

    #[cfg(target_arch = "wasm32")]
    pub(super) fn install(self, on_change: Option<Callback<usize>>) {
        let pointer = StoredValue::new(None::<(i32, i32, i32)>);
        let moved = StoredValue::new(false);
        let _ = use_event_listener(self.scrolling, leptos::ev::pointerdown, move |event| {
            if !event.is_primary() || event.button() != 0 {
                return;
            }
            self.begin();
            moved.set_value(false);
            pointer.set_value(Some((
                event.pointer_id(),
                event.client_x(),
                event.client_y(),
            )));
        });
        let _ = use_event_listener(self.scrolling, leptos::ev::pointermove, move |event| {
            let Some((id, x, y)) = pointer.get_value() else {
                return;
            };
            if event.pointer_id() != id {
                return;
            }
            let dx = event.client_x() - x;
            let dy = event.client_y() - y;
            if !moved.get_value() {
                if dx.abs().max(dy.abs()) < 8 {
                    return;
                }
                if dy.abs() >= dx.abs() {
                    pointer.set_value(None);
                    self.finish();
                    return;
                }
                moved.set_value(true);
                if let Some(rail) = self.scrolling.get_untracked() {
                    let _ = rail.set_pointer_capture(id);
                }
            }
            self.track(f64::from(dx));
        });
        let commit = move || {
            let index = self
                .drag
                .with_value(|drag| drag.as_ref().and_then(|drag| drag.pending));
            // Clear drag ownership before navigation, which may dispose this rail.
            self.clear();
            if let Some(index) = index
                && let Some(on_change) = on_change
            {
                on_change.run(index);
            }
            self.finish();
        };
        let _ = use_event_listener(window(), leptos::ev::pointerup, move |event| {
            let Some((id, x, _)) = pointer.get_value() else {
                return;
            };
            if event.pointer_id() != id {
                return;
            }
            pointer.set_value(None);
            if moved.get_value() {
                self.track(f64::from(event.client_x() - x));
                commit();
            } else {
                self.clear();
            }
        });
        let cancel = move || {
            pointer.set_value(None);
            self.finish();
        };
        let _ = use_event_listener(window(), leptos::ev::pointercancel, move |_| cancel());
        let _ = use_event_listener(
            self.scrolling,
            leptos::ev::lostpointercapture,
            move |event| {
                if event.target() == event.current_target() && pointer.with_value(Option::is_some) {
                    cancel();
                }
            },
        );
        let _ = use_event_listener(window(), leptos::ev::blur, move |_| cancel());
        let _ = use_event_listener(window(), leptos::ev::resize, move |_| cancel());
        let _ = use_event_listener(
            self.scrolling,
            leptos::ev::Custom::<web_sys::Event>::new("scrollend"),
            move |_| {
                if self.wheel_active.get_value() && pointer.with_value(Option::is_none) {
                    commit();
                }
            },
        );
        let _ = use_event_listener_with_options(
            self.scrolling,
            leptos::ev::click,
            move |event| {
                if event.detail() != 0 && moved.get_value() {
                    event.prevent_default();
                    event.stop_immediate_propagation();
                    moved.set_value(false);
                }
            },
            UseEventListenerOptions::default().capture(true),
        );
        on_cleanup(move || self.clear());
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
            self.origin + (self.items[*index].center - self.origin) * progress
        });
        self.pending = found.as_ref().map(|(index, _)| *index);
        self.set_segment(found.map(|(_, marker)| marker));
        self.progress = progress;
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
    fn read(node: web_sys::Node, origin: f64, center: f64) -> Option<Self> {
        let node = node.dyn_into::<web_sys::HtmlElement>().ok()?;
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
        #[cfg(target_arch = "wasm32")]
        let default_target = node
            .get_attribute("data-rail-default-target")
            .and_then(|name| {
                targets
                    .iter()
                    .find(|(target, _)| target == &name)
                    .map(|(_, marker)| marker.clone())
            });
        let rect = node.get_bounding_client_rect();
        Some(Self {
            node,
            indicator,
            targets,
            #[cfg(target_arch = "wasm32")]
            default_target,
            center: origin + rect.left() + rect.width() / 2.0 - center,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::tab_rail_pending_indicator_opacity;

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
}
