//! Terminal clipboard read and write boundary.

use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::views::terminal) enum ClipboardReadError {
    Unsupported,
    Rejected,
}

pub(in crate::views::terminal) struct ClipboardReadRequest(js_sys::Promise);

impl ClipboardReadRequest {
    pub(in crate::views::terminal) async fn resolve(self) -> Result<String, ClipboardReadError> {
        JsFuture::from(self.0)
            .await
            .map_err(|_| ClipboardReadError::Rejected)?
            .as_string()
            .ok_or(ClipboardReadError::Rejected)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::views::terminal) enum ClipboardWriteError {
    Unsupported,
    Rejected,
}

pub(in crate::views::terminal) struct ClipboardWriteRequest(js_sys::Promise);

impl ClipboardWriteRequest {
    pub(in crate::views::terminal) async fn resolve(self) -> Result<(), ClipboardWriteError> {
        JsFuture::from(self.0)
            .await
            .map(|_| ())
            .map_err(|_| ClipboardWriteError::Rejected)
    }
}

pub(in crate::views::terminal) fn request_clipboard_read()
-> Result<ClipboardReadRequest, ClipboardReadError> {
    let clipboard = browser_clipboard().map_err(|()| ClipboardReadError::Unsupported)?;
    let read_text =
        clipboard_function(&clipboard, "readText").map_err(|()| ClipboardReadError::Unsupported)?;
    let promise = read_text
        .call0(&clipboard)
        .map_err(|_| ClipboardReadError::Rejected)?
        .dyn_into::<js_sys::Promise>()
        .map_err(|_| ClipboardReadError::Rejected)?;

    Ok(ClipboardReadRequest(promise))
}

pub(in crate::views::terminal) fn request_clipboard_write(
    text: &str,
) -> Result<ClipboardWriteRequest, ClipboardWriteError> {
    let clipboard = browser_clipboard().map_err(|()| ClipboardWriteError::Unsupported)?;
    let write_text = clipboard_function(&clipboard, "writeText")
        .map_err(|()| ClipboardWriteError::Unsupported)?;
    let promise = write_text
        .call1(&clipboard, &JsValue::from_str(text))
        .map_err(|_| ClipboardWriteError::Rejected)?
        .dyn_into::<js_sys::Promise>()
        .map_err(|_| ClipboardWriteError::Rejected)?;

    Ok(ClipboardWriteRequest(promise))
}

fn browser_clipboard() -> Result<JsValue, ()> {
    let window = web_sys::window().ok_or(())?;
    let clipboard =
        js_sys::Reflect::get(window.navigator().as_ref(), &JsValue::from_str("clipboard"))
            .map_err(|_| ())?;
    if clipboard.is_null() || clipboard.is_undefined() {
        return Err(());
    }
    Ok(clipboard)
}

fn clipboard_function(clipboard: &JsValue, name: &str) -> Result<js_sys::Function, ()> {
    js_sys::Reflect::get(clipboard, &JsValue::from_str(name))
        .map_err(|_| ())?
        .dyn_into::<js_sys::Function>()
        .map_err(|_| ())
}
