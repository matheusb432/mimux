//! Optional, short tactile feedback for browser interactions.

use leptos::prelude::*;
use wasm_bindgen::{JsCast, JsValue};

/// A best-effort haptic actuator; unsupported browsers silently do nothing.
#[derive(Clone, Copy)]
pub(crate) struct HapticFeedback {
    tap: Callback<()>,
}

/// Returns the browser's haptic feedback capability without requesting permission.
pub(crate) fn use_haptic_feedback() -> HapticFeedback {
    HapticFeedback {
        tap: Callback::new(move |()| request_tap()),
    }
}

impl HapticFeedback {
    /// Produces one subtle tap when vibration is available and permitted.
    pub(crate) fn tap(self) {
        self.tap.run(());
    }
}

fn request_tap() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let navigator = window.navigator();
    // Feature detection also covers browsers without a Vibration API binding.
    let Ok(method) = js_sys::Reflect::get(&navigator, &JsValue::from_str("vibrate")) else {
        return;
    };
    if let Some(vibrate) = method.dyn_ref::<js_sys::Function>() {
        let _ = vibrate.call1(&navigator, &JsValue::from_f64(12.0));
    }
}
