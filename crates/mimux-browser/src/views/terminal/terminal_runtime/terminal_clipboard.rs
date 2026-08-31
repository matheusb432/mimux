//! Terminal clipboard read and write boundary.

use thiserror::Error;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub(in crate::views::terminal) enum ClipboardError {
    #[error("the browser Clipboard API is unavailable")]
    Unsupported,
    #[error("the browser rejected clipboard access")]
    Rejected,
}

pub(in crate::views::terminal) struct ClipboardReadRequest(js_sys::Promise);

impl ClipboardReadRequest {
    pub(in crate::views::terminal) async fn resolve(self) -> Result<String, ClipboardError> {
        JsFuture::from(self.0)
            .await
            .map_err(|_| ClipboardError::Rejected)?
            .as_string()
            .ok_or(ClipboardError::Rejected)
    }
}

pub(in crate::views::terminal) struct ClipboardWriteRequest(js_sys::Promise);

impl ClipboardWriteRequest {
    pub(in crate::views::terminal) async fn resolve(self) -> Result<(), ClipboardError> {
        JsFuture::from(self.0)
            .await
            .map(|_| ())
            .map_err(|_| ClipboardError::Rejected)
    }
}

pub(in crate::views::terminal) fn request_clipboard_read()
-> Result<ClipboardReadRequest, ClipboardError> {
    let clipboard = browser_clipboard()?;
    let read_text = clipboard_function(&clipboard, "readText")?;
    let promise = read_text
        .call0(&clipboard)
        .map_err(|_| ClipboardError::Rejected)?
        .dyn_into::<js_sys::Promise>()
        .map_err(|_| ClipboardError::Rejected)?;

    Ok(ClipboardReadRequest(promise))
}

pub(in crate::views::terminal) fn request_clipboard_write(
    text: &str,
) -> Result<ClipboardWriteRequest, ClipboardError> {
    let clipboard = browser_clipboard()?;
    let write_text = clipboard_function(&clipboard, "writeText")?;
    let promise = write_text
        .call1(&clipboard, &JsValue::from_str(text))
        .map_err(|_| ClipboardError::Rejected)?
        .dyn_into::<js_sys::Promise>()
        .map_err(|_| ClipboardError::Rejected)?;

    Ok(ClipboardWriteRequest(promise))
}

fn browser_clipboard() -> Result<JsValue, ClipboardError> {
    let window = web_sys::window().ok_or(ClipboardError::Unsupported)?;
    let clipboard =
        js_sys::Reflect::get(window.navigator().as_ref(), &JsValue::from_str("clipboard"))
            .map_err(|_| ClipboardError::Unsupported)?;
    if clipboard.is_null() || clipboard.is_undefined() {
        return Err(ClipboardError::Unsupported);
    }
    Ok(clipboard)
}

fn clipboard_function(clipboard: &JsValue, name: &str) -> Result<js_sys::Function, ClipboardError> {
    js_sys::Reflect::get(clipboard, &JsValue::from_str(name))
        .map_err(|_| ClipboardError::Unsupported)?
        .dyn_into::<js_sys::Function>()
        .map_err(|_| ClipboardError::Unsupported)
}
