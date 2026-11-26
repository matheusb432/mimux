//! Application-lifetime synchronization with the browser's visual viewport.

use std::{cell::Cell, rc::Rc};

use leptos::{
    leptos_dom::helpers::{AnimationFrameRequestHandle, request_animation_frame_with_handle},
    prelude::*,
};
use send_wrapper::SendWrapper;
use wasm_bindgen::{JsCast, closure::Closure};

use crate::shared::keyboard_viewport::{SoftwareKeyboardContext, SoftwareKeyboardShowing};

const SOFTWARE_KEYBOARD_INSET_HEIGHT_PX_MIN: f64 = 64.0;
const KEYBOARD_VIEWPORT_HEIGHT_PROPERTY: &str = "--keyboard-viewport-height";
const SOFTWARE_KEYBOARD_INSET_HEIGHT_PROPERTY: &str = "--software-keyboard-inset-height";
const WINDOW_EVENT_NAMES: [&str; 2] = ["resize", "pageshow"];
const DOCUMENT_EVENT_NAMES: [&str; 3] = ["visibilitychange", "focusin", "focusout"];
const VISUAL_VIEWPORT_EVENT_NAMES: [&str; 2] = ["resize", "scroll"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum KeyboardFocus {
    Other,
    TextEditing,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct KeyboardViewportObservation {
    layout_viewport_height_px: f64,
    visual_viewport_height_px: f64,
    visual_viewport_offset_top_px: f64,
    visual_viewport_scale: f64,
    focus: KeyboardFocus,
    software_keyboard_shown_before: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct KeyboardViewportMetrics {
    keyboard_viewport_height_px: Option<f64>,
    software_keyboard_inset_height_px: f64,
}

impl KeyboardViewportMetrics {
    const NONE: Self = Self {
        keyboard_viewport_height_px: None,
        software_keyboard_inset_height_px: 0.0,
    };

    fn from_observation(observation: KeyboardViewportObservation) -> Self {
        if (observation.visual_viewport_scale - 1.0).abs() > 0.01 {
            return Self::NONE;
        }

        let layout_viewport_height_px = observation.layout_viewport_height_px.max(0.0);
        let visual_viewport_height_px = observation
            .visual_viewport_height_px
            .max(0.0)
            .min(layout_viewport_height_px);
        let visual_viewport_bottom_px = (observation.visual_viewport_offset_top_px.max(0.0)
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
        if software_keyboard_inset_height_px == 0.0
            || (!observation.software_keyboard_shown_before
                && observation.focus != KeyboardFocus::TextEditing)
        {
            return Self::NONE;
        }

        Self {
            keyboard_viewport_height_px: (software_keyboard_inset_height_px > 0.0)
                .then_some(visual_viewport_height_px),
            software_keyboard_inset_height_px,
        }
    }
}

#[derive(Clone, Copy)]
struct SoftwareKeyboardSignals {
    inset_height_px: RwSignal<f64>,
    showing: RwSignal<Option<SoftwareKeyboardShowing>>,
    showing_last: StoredValue<Option<SoftwareKeyboardShowing>>,
}

impl SoftwareKeyboardSignals {
    fn set_inset_height_px(self, inset_height_px: f64) {
        // Viewport scrolls report the same inset many times a second.
        if self.inset_height_px.get_untracked().to_bits() != inset_height_px.to_bits() {
            self.inset_height_px.set(inset_height_px);
        }
        let shown = inset_height_px > 0.0;
        if shown == self.showing.get_untracked().is_some() {
            return;
        }
        let showing = shown.then(|| SoftwareKeyboardShowing::after(self.showing_last.get_value()));
        if showing.is_some() {
            self.showing_last.set_value(showing);
        }
        self.showing.set(showing);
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
        for event in WINDOW_EVENT_NAMES {
            let _ = self
                .window
                .remove_event_listener_with_callback(event, callback);
        }
        for event in DOCUMENT_EVENT_NAMES {
            let _ = self
                .document
                .remove_event_listener_with_callback(event, callback);
        }
        if let Some(visual_viewport) = &self.visual_viewport {
            for event in VISUAL_VIEWPORT_EVENT_NAMES {
                let _ = visual_viewport.remove_event_listener_with_callback(event, callback);
            }
        }
        if let Some(frame) = self.pending_frame.take() {
            frame.cancel();
        }
    }
}

pub(super) fn install_keyboard_viewport_metrics() {
    let keyboard = SoftwareKeyboardSignals {
        inset_height_px: RwSignal::new(0.0),
        showing: RwSignal::new(None),
        showing_last: StoredValue::new(None),
    };
    provide_context(SoftwareKeyboardContext {
        shown: Signal::derive(move || keyboard.showing.get().is_some()),
        showing: keyboard.showing.into(),
        inset_height_px: keyboard.inset_height_px.into(),
    });
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };
    let visual_viewport = window.visual_viewport();
    window.scroll_to_with_x_and_y(0.0, 0.0);
    update_keyboard_viewport_metrics(&window, &document, visual_viewport.as_ref(), keyboard);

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
        update_keyboard_viewport_metrics(
            &update_window,
            &update_document,
            update_visual_viewport.as_ref(),
            keyboard,
        );
        if update_pending_frame.get().is_none() {
            let frame_pending = Rc::clone(&update_pending_frame);
            let frame_window = update_window.clone();
            let frame_document = update_document.clone();
            let frame_viewport = update_visual_viewport.clone();
            update_pending_frame.set(
                request_animation_frame_with_handle(move || {
                    frame_pending.set(None);
                    update_keyboard_viewport_metrics(
                        &frame_window,
                        &frame_document,
                        frame_viewport.as_ref(),
                        keyboard,
                    );
                })
                .ok(),
            );
        }
    });
    let callback = update.as_ref().unchecked_ref();
    for event in WINDOW_EVENT_NAMES {
        let _ = window.add_event_listener_with_callback(event, callback);
    }
    for event in DOCUMENT_EVENT_NAMES {
        let _ = document.add_event_listener_with_callback(event, callback);
    }
    if let Some(visual_viewport) = &visual_viewport {
        for event in VISUAL_VIEWPORT_EVENT_NAMES {
            let _ = visual_viewport.add_event_listener_with_callback(event, callback);
        }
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
    document: &web_sys::Document,
    visual_viewport: Option<&web_sys::VisualViewport>,
    keyboard: SoftwareKeyboardSignals,
) {
    let layout_viewport_height_px = window
        .inner_height()
        .ok()
        .and_then(|height| height.as_f64())
        .unwrap_or(0.0);
    let (visual_viewport_height_px, visual_viewport_offset_top_px, visual_viewport_scale) =
        visual_viewport.map_or((layout_viewport_height_px, 0.0, 1.0), |visual_viewport| {
            (
                visual_viewport.height(),
                visual_viewport.offset_top(),
                visual_viewport.scale(),
            )
        });
    if layout_viewport_height_px <= 0.0 || visual_viewport_height_px <= 0.0 {
        return;
    }
    let metrics = KeyboardViewportMetrics::from_observation(KeyboardViewportObservation {
        layout_viewport_height_px,
        visual_viewport_height_px,
        visual_viewport_offset_top_px,
        visual_viewport_scale,
        focus: keyboard_focus(document),
        software_keyboard_shown_before: keyboard.showing.get_untracked().is_some(),
    });
    keyboard.set_inset_height_px(metrics.software_keyboard_inset_height_px);
    let Some(root) = document
        .document_element()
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

fn keyboard_focus(document: &web_sys::Document) -> KeyboardFocus {
    document
        .active_element()
        .map_or(KeyboardFocus::Other, |element| {
            if element_accepts_text_editing(&element) {
                KeyboardFocus::TextEditing
            } else {
                KeyboardFocus::Other
            }
        })
}

fn element_accepts_text_editing(element: &web_sys::Element) -> bool {
    if let Some(input) = element.dyn_ref::<web_sys::HtmlInputElement>() {
        return !input.disabled()
            && !input.read_only()
            && input_type_accepts_text_editing(&input.type_());
    }
    if let Some(textarea) = element.dyn_ref::<web_sys::HtmlTextAreaElement>() {
        return !textarea.disabled() && !textarea.read_only();
    }
    element
        .dyn_ref::<web_sys::HtmlElement>()
        .is_some_and(web_sys::HtmlElement::is_content_editable)
}

fn input_type_accepts_text_editing(input_type: &str) -> bool {
    matches!(
        input_type,
        "email" | "number" | "password" | "search" | "tel" | "text" | "url"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observation(
        layout_viewport_height_px: f64,
        visual_viewport_height_px: f64,
        visual_viewport_offset_top_px: f64,
    ) -> KeyboardViewportObservation {
        KeyboardViewportObservation {
            layout_viewport_height_px,
            visual_viewport_height_px,
            visual_viewport_offset_top_px,
            visual_viewport_scale: 1.0,
            focus: KeyboardFocus::TextEditing,
            software_keyboard_shown_before: false,
        }
    }

    fn assert_pixels_equal(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() <= f64::EPSILON,
            "expected {expected}px, got {actual}px"
        );
    }

    #[test]
    fn viewport_height_tracks_the_visible_area_without_subtracting_the_keyboard_twice() {
        let metrics = KeyboardViewportMetrics::from_observation(observation(844.0, 524.0, 0.0));

        assert_pixels_equal(metrics.keyboard_viewport_height_px.unwrap(), 524.0);
        assert_pixels_equal(metrics.software_keyboard_inset_height_px, 320.0);
    }

    #[test]
    fn viewport_offset_is_excluded_from_the_bottom_keyboard_inset() {
        let metrics = KeyboardViewportMetrics::from_observation(observation(844.0, 524.0, 40.0));

        assert_pixels_equal(metrics.keyboard_viewport_height_px.unwrap(), 524.0);
        assert_pixels_equal(metrics.software_keyboard_inset_height_px, 280.0);
    }

    #[test]
    fn small_browser_viewport_differences_do_not_cap_the_app_height() {
        let metrics = KeyboardViewportMetrics::from_observation(observation(896.0, 848.0, 0.0));

        assert_eq!(metrics.keyboard_viewport_height_px, None);
        assert_pixels_equal(metrics.software_keyboard_inset_height_px, 0.0);
    }

    #[test]
    fn equal_viewport_measurements_leave_css_in_charge_of_app_height() {
        let mut observation = observation(848.0, 848.0, 0.0);
        observation.software_keyboard_shown_before = true;

        let metrics = KeyboardViewportMetrics::from_observation(observation);

        assert_eq!(metrics.keyboard_viewport_height_px, None);
        assert_pixels_equal(metrics.software_keyboard_inset_height_px, 0.0);
    }

    #[test]
    fn visual_zoom_clears_keyboard_viewport_measurements() {
        let mut observation = observation(896.0, 418.0, 0.0);
        observation.visual_viewport_scale = 2.0;
        observation.software_keyboard_shown_before = true;

        let metrics = KeyboardViewportMetrics::from_observation(observation);

        assert_eq!(metrics.keyboard_viewport_height_px, None);
        assert_pixels_equal(metrics.software_keyboard_inset_height_px, 0.0);
    }

    #[test]
    fn shrunken_viewport_remains_keyboard_sized_after_focus_moves_to_a_button() {
        let mut observation = observation(896.0, 418.0, 0.0);
        observation.focus = KeyboardFocus::Other;
        observation.software_keyboard_shown_before = true;

        let metrics = KeyboardViewportMetrics::from_observation(observation);

        assert_pixels_equal(metrics.keyboard_viewport_height_px.unwrap(), 418.0);
        assert_pixels_equal(metrics.software_keyboard_inset_height_px, 478.0);
    }

    #[test]
    fn non_editing_focus_does_not_turn_visual_viewport_changes_into_a_keyboard() {
        let mut observation = observation(896.0, 418.0, 0.0);
        observation.focus = KeyboardFocus::Other;

        let metrics = KeyboardViewportMetrics::from_observation(observation);

        assert_eq!(metrics.keyboard_viewport_height_px, None);
        assert_pixels_equal(metrics.software_keyboard_inset_height_px, 0.0);
    }
}
