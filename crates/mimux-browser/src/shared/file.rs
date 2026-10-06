use thiserror::Error;
use wasm_bindgen::JsValue;

use super::error::opaque_diagnostic;

#[derive(Debug, Error)]
#[error("the browser file API rejected the operation")]
pub(crate) struct BrowserFileError(#[source] anyhow::Error);

impl From<JsValue> for BrowserFileError {
    fn from(error: JsValue) -> Self {
        Self(opaque_diagnostic(&error))
    }
}

pub(crate) struct ObjectUrl(String);

impl ObjectUrl {
    pub(crate) fn try_new(bytes: &[u8], content_type: &str) -> Result<Self, BrowserFileError> {
        let parts = js_sys::Array::new();
        parts.push(&js_sys::Uint8Array::from(bytes));
        let options = web_sys::BlobPropertyBag::new();
        options.set_type(content_type);
        let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(parts.as_ref(), &options)?;
        Ok(Self(web_sys::Url::create_object_url_with_blob(&blob)?))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl Drop for ObjectUrl {
    fn drop(&mut self) {
        let _ = web_sys::Url::revoke_object_url(&self.0);
    }
}
