//! Terminal clipboard write boundary.

use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::pages::terminal) enum ClipboardWriteError {
    Unsupported,
    Rejected,
}

pub(in crate::pages::terminal) struct ClipboardWriteRequest(js_sys::Promise);

impl ClipboardWriteRequest {
    pub(in crate::pages::terminal) async fn resolve(self) -> Result<(), ClipboardWriteError> {
        JsFuture::from(self.0)
            .await
            .map(|_| ())
            .map_err(|_| ClipboardWriteError::Rejected)
    }
}

pub(in crate::pages::terminal) fn request_clipboard_write(
    text: &str,
) -> Result<ClipboardWriteRequest, ClipboardWriteError> {
    let Some(window) = web_sys::window() else {
        return Err(ClipboardWriteError::Unsupported);
    };
    let navigator = window.navigator();
    let clipboard = js_sys::Reflect::get(navigator.as_ref(), &JsValue::from_str("clipboard"))
        .map_err(|_| ClipboardWriteError::Unsupported)?;
    if clipboard.is_null() || clipboard.is_undefined() {
        return Err(ClipboardWriteError::Unsupported);
    }
    let write_text = js_sys::Reflect::get(&clipboard, &JsValue::from_str("writeText"))
        .map_err(|_| ClipboardWriteError::Unsupported)?
        .dyn_into::<js_sys::Function>()
        .map_err(|_| ClipboardWriteError::Unsupported)?;
    let promise = write_text
        .call1(&clipboard, &JsValue::from_str(text))
        .map_err(|_| ClipboardWriteError::Rejected)?
        .dyn_into::<js_sys::Promise>()
        .map_err(|_| ClipboardWriteError::Rejected)?;

    Ok(ClipboardWriteRequest(promise))
}
