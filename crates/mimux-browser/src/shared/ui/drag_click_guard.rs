use leptos::{html, prelude::*};
use leptos_use_event_listener::{UseEventListenerOptions, use_event_listener_with_options};

/// Pointer travel on either axis that turns a press into a drag.
const DRAG_THRESHOLD_PX: i32 = 8;

pub(crate) fn drag_threshold_reached(horizontal_travel_px: i32, vertical_travel_px: i32) -> bool {
    horizontal_travel_px
        .saturating_abs()
        .max(vertical_travel_px.saturating_abs())
        >= DRAG_THRESHOLD_PX
}

/// Swallows the click that ends a pointer drag so it does not activate the control under the
/// pointer.
#[derive(Clone, Copy)]
pub(crate) struct DragClickGuard {
    dragged: StoredValue<bool>,
}

impl DragClickGuard {
    /// Intercepts clicks on `target` and its descendants during the capture phase.
    pub(crate) fn install(target: NodeRef<html::Div>) -> Self {
        let guard = Self {
            dragged: StoredValue::new(false),
        };
        let _ = use_event_listener_with_options(
            target,
            leptos::ev::click,
            move |event| guard.suppress_click(&event),
            UseEventListenerOptions::default().capture(true),
        );
        guard
    }

    pub(crate) fn is_dragged(self) -> bool {
        self.dragged.get_value()
    }

    pub(crate) fn mark_dragged(self) {
        self.dragged.set_value(true);
    }

    pub(crate) fn reset(self) {
        self.dragged.set_value(false);
    }

    fn suppress_click(self, event: &web_sys::MouseEvent) {
        // Keyboard activation reports no click count and never ends a drag.
        if event.detail() != 0 && self.is_dragged() {
            event.prevent_default();
            event.stop_immediate_propagation();
            self.reset();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::drag_threshold_reached;

    #[test]
    fn drag_starts_once_either_axis_reaches_the_threshold() {
        assert!(!drag_threshold_reached(0, 0));
        assert!(!drag_threshold_reached(7, -7));
        assert!(drag_threshold_reached(8, 0));
        assert!(drag_threshold_reached(0, -8));
        assert!(drag_threshold_reached(i32::MIN, 0));
    }
}
