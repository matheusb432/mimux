//! Browser clipboard read and write boundary.
//!
//! Requests start synchronously so they run within the caller's user activation,
//! which iOS requires for clipboard access.

use futures_util::future::{Either, select};
use gloo_timers::future::TimeoutFuture;
use thiserror::Error;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

/// Bounds how long a clipboard request may wait for the browser, including permission prompts.
const CLIPBOARD_REQUEST_TIMEOUT_MS: u32 = 5_000;

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub(crate) enum ClipboardError {
    #[error("the browser Clipboard API is unavailable")]
    Unsupported,
    #[error("the browser rejected clipboard access")]
    Rejected,
    #[error("the browser did not complete the clipboard request in time")]
    TimedOut,
}

pub(crate) struct ClipboardReadRequest(js_sys::Promise);

impl ClipboardReadRequest {
    pub(crate) async fn resolve(self) -> Result<String, ClipboardError> {
        resolve_within_timeout(self.0)
            .await?
            .as_string()
            .ok_or(ClipboardError::Rejected)
    }
}

pub(crate) fn request_clipboard_read() -> Result<ClipboardReadRequest, ClipboardError> {
    let clipboard = browser_clipboard()?;
    let read_text = clipboard_function(&clipboard, "readText")?;
    let promise = read_text
        .call0(&clipboard)
        .map_err(|_| ClipboardError::Rejected)?
        .dyn_into::<js_sys::Promise>()
        .map_err(|_| ClipboardError::Rejected)?;

    Ok(ClipboardReadRequest(promise))
}

/// The browser offers clipboard reads, which browsers expose on secure pages.
pub(crate) fn clipboard_read_supported() -> bool {
    browser_clipboard()
        .and_then(|clipboard| clipboard_function(&clipboard, "readText"))
        .is_ok()
}

/// Starts writing `text` to the clipboard immediately and returns a future for the outcome.
pub(crate) fn copy_text(text: &str) -> impl Future<Output = Result<(), ClipboardError>> + use<> {
    let request = request_clipboard_write(text);
    async move {
        resolve_within_timeout(request?).await?;
        Ok(())
    }
}

fn request_clipboard_write(text: &str) -> Result<js_sys::Promise, ClipboardError> {
    let clipboard = browser_clipboard()?;
    let write_text = clipboard_function(&clipboard, "writeText")?;
    write_text
        .call1(&clipboard, &JsValue::from_str(text))
        .map_err(|_| ClipboardError::Rejected)?
        .dyn_into::<js_sys::Promise>()
        .map_err(|_| ClipboardError::Rejected)
}

async fn resolve_within_timeout(promise: js_sys::Promise) -> Result<JsValue, ClipboardError> {
    let request = JsFuture::from(promise);
    let timeout = TimeoutFuture::new(CLIPBOARD_REQUEST_TIMEOUT_MS);
    futures_util::pin_mut!(request, timeout);
    match select(request, timeout).await {
        Either::Left((result, _)) => result.map_err(|_| ClipboardError::Rejected),
        Either::Right(((), _)) => Err(ClipboardError::TimedOut),
    }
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
