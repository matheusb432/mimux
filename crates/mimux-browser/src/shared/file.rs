use wasm_bindgen_futures::JsFuture;

pub(crate) struct ObjectUrl(String);

impl ObjectUrl {
    pub(crate) fn try_new(bytes: &[u8], content_type: &str) -> Result<Self, wasm_bindgen::JsValue> {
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

pub(crate) async fn read_file_bytes(file: web_sys::File) -> Result<Vec<u8>, wasm_bindgen::JsValue> {
    let buffer = JsFuture::from(file.array_buffer()).await?;
    Ok(js_sys::Uint8Array::new(&buffer).to_vec())
}
