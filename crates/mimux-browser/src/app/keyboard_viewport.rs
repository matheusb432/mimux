//! Application-lifetime synchronization with the browser's visual viewport.

use std::{cell::Cell, rc::Rc};

use leptos::{
    leptos_dom::helpers::{AnimationFrameRequestHandle, request_animation_frame_with_handle},
    prelude::on_cleanup,
};
use send_wrapper::SendWrapper;
use wasm_bindgen::{JsCast, closure::Closure};

const SOFTWARE_KEYBOARD_INSET_HEIGHT_PX_MIN: f64 = 64.0;
const KEYBOARD_VIEWPORT_HEIGHT_PROPERTY: &str = "--keyboard-viewport-height";
const SOFTWARE_KEYBOARD_INSET_HEIGHT_PROPERTY: &str = "--software-keyboard-inset-height";

#[derive(Clone, Copy, Debug, PartialEq)]
struct KeyboardViewportMetrics {
    keyboard_viewport_height_px: Option<f64>,
    software_keyboard_inset_height_px: f64,
}

impl KeyboardViewportMetrics {
    fn from_dimensions(
        layout_viewport_height_px: f64,
        visual_viewport_height_px: f64,
        visual_viewport_offset_top_px: f64,
    ) -> Self {
        let layout_viewport_height_px = layout_viewport_height_px.max(0.0);
        let visual_viewport_height_px = visual_viewport_height_px
            .max(0.0)
            .min(layout_viewport_height_px);
        let visual_viewport_bottom_px = (visual_viewport_offset_top_px.max(0.0)
            + visual_viewport_height_px)
            .min(layout_viewport_height_px);
        let bottom_inset_height_px =
            (layout_viewport_height_px - visual_viewport_bottom_px).max(0.0);
        let software_keyboard_inset_height_px =
            if bottom_inset_height_px > SOFTWARE_KEYBOARD_INSET_HEIGHT_PX_MIN {
                bottom_inset_height_px
            } else {
                0.0
            };

        Self {
            keyboard_viewport_height_px: (software_keyboard_inset_height_px > 0.0)
                .then_some(visual_viewport_height_px),
            software_keyboard_inset_height_px,
        }
    }
}

struct KeyboardViewportListeners {
    window: web_sys::Window,
    document: web_sys::Document,
    visual_viewport: Option<web_sys::VisualViewport>,
    pending_frame: Rc<Cell<Option<AnimationFrameRequestHandle>>>,
    update: Closure<dyn FnMut(web_sys::Event)>,
}

impl KeyboardViewportListeners {
    fn remove(&self) {
        let callback = self.update.as_ref().unchecked_ref();
        for event in ["resize", "pageshow"] {
            let _ = self
                .window
                .remove_event_listener_with_callback(event, callback);
        }
        let _ = self
            .document
            .remove_event_listener_with_callback("visibilitychange", callback);
        if let Some(visual_viewport) = &self.visual_viewport {
            let _ = visual_viewport.remove_event_listener_with_callback("resize", callback);
            let _ = visual_viewport.remove_event_listener_with_callback("scroll", callback);
        }
        if let Some(frame) = self.pending_frame.take() {
            frame.cancel();
        }
    }
}

pub(super) fn install_keyboard_viewport_metrics() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };
    let visual_viewport = window.visual_viewport();
    window.scroll_to_with_x_and_y(0.0, 0.0);
    update_keyboard_viewport_metrics(&window, visual_viewport.as_ref());

    let pending_frame = Rc::new(Cell::new(None));
    let update_pending_frame = Rc::clone(&pending_frame);
    let update_window = window.clone();
    let update_document = document.clone();
    let update_visual_viewport = visual_viewport.clone();
    let update = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
        if update_document.hidden() {
            return;
        }
        if matches!(event.type_().as_str(), "pageshow" | "visibilitychange") {
            update_window.scroll_to_with_x_and_y(0.0, 0.0);
        }
        update_keyboard_viewport_metrics(&update_window, update_visual_viewport.as_ref());
        if update_pending_frame.get().is_none() {
            let frame_pending = Rc::clone(&update_pending_frame);
            let frame_window = update_window.clone();
            let frame_viewport = update_visual_viewport.clone();
            update_pending_frame.set(
                request_animation_frame_with_handle(move || {
                    frame_pending.set(None);
                    update_keyboard_viewport_metrics(&frame_window, frame_viewport.as_ref());
                })
                .ok(),
            );
        }
    });
    let callback = update.as_ref().unchecked_ref();
    for event in ["resize", "pageshow"] {
        let _ = window.add_event_listener_with_callback(event, callback);
    }
    let _ = document.add_event_listener_with_callback("visibilitychange", callback);
    if let Some(visual_viewport) = &visual_viewport {
        let _ = visual_viewport.add_event_listener_with_callback("resize", callback);
        let _ = visual_viewport.add_event_listener_with_callback("scroll", callback);
    }

    let listeners = SendWrapper::new(KeyboardViewportListeners {
        window,
        document,
        visual_viewport,
        pending_frame,
        update,
    });
    on_cleanup(move || listeners.remove());
}

fn update_keyboard_viewport_metrics(
    window: &web_sys::Window,
    visual_viewport: Option<&web_sys::VisualViewport>,
) {
    if visual_viewport.is_some_and(|viewport| (viewport.scale() - 1.0).abs() > 0.01) {
        return;
    }
    let layout_viewport_height_px = window
        .inner_height()
        .ok()
        .and_then(|height| height.as_f64())
        .unwrap_or(0.0);
    let (visual_viewport_height_px, visual_viewport_offset_top_px) = visual_viewport
        .map_or((layout_viewport_height_px, 0.0), |visual_viewport| {
            (visual_viewport.height(), visual_viewport.offset_top())
        });
    if layout_viewport_height_px <= 0.0 || visual_viewport_height_px <= 0.0 {
        return;
    }
    let metrics = KeyboardViewportMetrics::from_dimensions(
        layout_viewport_height_px,
        visual_viewport_height_px,
        visual_viewport_offset_top_px,
    );
    let Some(root) = window
        .document()
        .and_then(|document| document.document_element())
        .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
    else {
        return;
    };
    if let Some(height) = metrics.keyboard_viewport_height_px {
        let _ = root
            .style()
            .set_property(KEYBOARD_VIEWPORT_HEIGHT_PROPERTY, &format!("{height}px"));
    } else {
        let _ = root
            .style()
            .remove_property(KEYBOARD_VIEWPORT_HEIGHT_PROPERTY);
    }
    let _ = root.style().set_property(
        SOFTWARE_KEYBOARD_INSET_HEIGHT_PROPERTY,
        &format!("{}px", metrics.software_keyboard_inset_height_px),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_pixels_equal(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() <= f64::EPSILON,
            "expected {expected}px, got {actual}px"
        );
    }

    #[test]
    fn viewport_height_tracks_the_visible_area_without_subtracting_the_keyboard_twice() {
        let metrics = KeyboardViewportMetrics::from_dimensions(844.0, 524.0, 0.0);

        assert_pixels_equal(metrics.keyboard_viewport_height_px.unwrap(), 524.0);
        assert_pixels_equal(metrics.software_keyboard_inset_height_px, 320.0);
    }

    #[test]
    fn viewport_offset_is_excluded_from_the_bottom_keyboard_inset() {
        let metrics = KeyboardViewportMetrics::from_dimensions(844.0, 524.0, 40.0);

        assert_pixels_equal(metrics.keyboard_viewport_height_px.unwrap(), 524.0);
        assert_pixels_equal(metrics.software_keyboard_inset_height_px, 280.0);
    }

    #[test]
    fn small_browser_viewport_differences_do_not_cap_the_app_height() {
        let metrics = KeyboardViewportMetrics::from_dimensions(896.0, 848.0, 0.0);

        assert_eq!(metrics.keyboard_viewport_height_px, None);
        assert_pixels_equal(metrics.software_keyboard_inset_height_px, 0.0);
    }

    #[test]
    fn equal_viewport_measurements_leave_css_in_charge_of_app_height() {
        let metrics = KeyboardViewportMetrics::from_dimensions(848.0, 848.0, 0.0);

        assert_eq!(metrics.keyboard_viewport_height_px, None);
        assert_pixels_equal(metrics.software_keyboard_inset_height_px, 0.0);
    }
}
