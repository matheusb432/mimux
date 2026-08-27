//! Application-lifetime synchronization with the browser's visual viewport.

use leptos::prelude::on_cleanup;
use send_wrapper::SendWrapper;
use wasm_bindgen::{JsCast, closure::Closure};

const SOFTWARE_KEYBOARD_INSET_HEIGHT_PX_MIN: f64 = 64.0;
const VISUAL_VIEWPORT_HEIGHT_PROPERTY: &str = "--visual-viewport-height";
const SOFTWARE_KEYBOARD_INSET_HEIGHT_PROPERTY: &str = "--software-keyboard-inset-height";

#[derive(Clone, Copy, Debug, PartialEq)]
struct KeyboardViewportMetrics {
    visual_viewport_height_px: f64,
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
            visual_viewport_height_px,
            software_keyboard_inset_height_px,
        }
    }
}

struct KeyboardViewportListeners {
    window: web_sys::Window,
    visual_viewport: Option<web_sys::VisualViewport>,
    update: Closure<dyn FnMut(web_sys::Event)>,
}

impl KeyboardViewportListeners {
    fn remove(&self) {
        let callback = self.update.as_ref().unchecked_ref();
        let _ = self
            .window
            .remove_event_listener_with_callback("resize", callback);
        if let Some(visual_viewport) = &self.visual_viewport {
            let _ = visual_viewport.remove_event_listener_with_callback("resize", callback);
            let _ = visual_viewport.remove_event_listener_with_callback("scroll", callback);
        }
    }
}

pub(super) fn install_keyboard_viewport_metrics() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let visual_viewport = window.visual_viewport();
    update_keyboard_viewport_metrics(&window, visual_viewport.as_ref());

    let update_window = window.clone();
    let update_visual_viewport = visual_viewport.clone();
    let update = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
        update_keyboard_viewport_metrics(&update_window, update_visual_viewport.as_ref());
    });
    let callback = update.as_ref().unchecked_ref();
    let _ = window.add_event_listener_with_callback("resize", callback);
    if let Some(visual_viewport) = &visual_viewport {
        let _ = visual_viewport.add_event_listener_with_callback("resize", callback);
        let _ = visual_viewport.add_event_listener_with_callback("scroll", callback);
    }

    let listeners = SendWrapper::new(KeyboardViewportListeners {
        window,
        visual_viewport,
        update,
    });
    on_cleanup(move || listeners.remove());
}

fn update_keyboard_viewport_metrics(
    window: &web_sys::Window,
    visual_viewport: Option<&web_sys::VisualViewport>,
) {
    let layout_viewport_height_px = window
        .inner_height()
        .ok()
        .and_then(|height| height.as_f64())
        .unwrap_or(0.0);
    let (visual_viewport_height_px, visual_viewport_offset_top_px) = visual_viewport
        .map_or((layout_viewport_height_px, 0.0), |visual_viewport| {
            (visual_viewport.height(), visual_viewport.offset_top())
        });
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
    let _ = root.style().set_property(
        VISUAL_VIEWPORT_HEIGHT_PROPERTY,
        &format!("{}px", metrics.visual_viewport_height_px),
    );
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

        assert_pixels_equal(metrics.visual_viewport_height_px, 524.0);
        assert_pixels_equal(metrics.software_keyboard_inset_height_px, 320.0);
    }

    #[test]
    fn viewport_offset_is_excluded_from_the_bottom_keyboard_inset() {
        let metrics = KeyboardViewportMetrics::from_dimensions(844.0, 524.0, 40.0);

        assert_pixels_equal(metrics.visual_viewport_height_px, 524.0);
        assert_pixels_equal(metrics.software_keyboard_inset_height_px, 280.0);
    }

    #[test]
    fn small_browser_viewport_differences_are_not_classified_as_a_keyboard() {
        let metrics = KeyboardViewportMetrics::from_dimensions(844.0, 804.0, 0.0);

        assert_pixels_equal(metrics.visual_viewport_height_px, 804.0);
        assert_pixels_equal(metrics.software_keyboard_inset_height_px, 0.0);
    }
}
