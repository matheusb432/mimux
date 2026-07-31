//! Application-lifetime `VisualViewport` synchronization for the on-screen keyboard offset.

use wasm_bindgen::JsCast;

pub(super) fn install_keyboard_viewport_offset() {
    use wasm_bindgen::closure::Closure;

    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(viewport) = window.visual_viewport() else {
        set_keyboard_metrics(0.0);
        return;
    };
    let window_for_update = window.clone();
    let viewport_for_update = viewport.clone();
    let update = Closure::<dyn FnMut()>::new(move || {
        let keyboard_height_px = (window_for_update
            .inner_height()
            .ok()
            .and_then(|value| value.as_f64())
            .unwrap_or(0.0)
            - viewport_for_update.height()
            - viewport_for_update.offset_top())
        .max(0.0);
        set_keyboard_metrics(keyboard_height_px);
    });
    let _ = viewport.add_event_listener_with_callback("resize", update.as_ref().unchecked_ref());
    let _ = viewport.add_event_listener_with_callback("scroll", update.as_ref().unchecked_ref());
    // The application owns this listener for the full page lifetime.
    update.forget();
}

fn set_keyboard_metrics(keyboard_height_px: f64) {
    let Some(root) = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.document_element())
        .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
    else {
        return;
    };
    let _ = root
        .style()
        .set_property("--kb", &format!("{keyboard_height_px}px"));
    let state = if keyboard_height_px > 64.0 {
        "open"
    } else {
        "closed"
    };
    let _ = root.set_attribute("data-keyboard", state);
}
