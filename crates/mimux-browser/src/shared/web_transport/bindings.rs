//! Keep unstable WebTransport bindings local: web-sys's global unstable flag also changes pointer
//! coordinates.

use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = WebTransport)]
    #[derive(Clone)]
    pub type WebTransport;
    #[wasm_bindgen(constructor, catch, js_class = WebTransport)]
    pub fn new_with_options(url: &str, options: &js_sys::Object) -> Result<WebTransport, JsValue>;
    #[wasm_bindgen(method, getter)]
    pub fn ready(this: &WebTransport) -> js_sys::Promise;
    #[wasm_bindgen(method, getter)]
    pub fn closed(this: &WebTransport) -> js_sys::Promise;
    #[wasm_bindgen(method)]
    pub fn close(this: &WebTransport);
    #[wasm_bindgen(method, js_name = createBidirectionalStream)]
    pub fn create_bidirectional_stream(this: &WebTransport) -> js_sys::Promise;
    #[wasm_bindgen(method, getter, js_name = incomingUnidirectionalStreams)]
    pub fn incoming_unidirectional_streams(this: &WebTransport) -> web_sys::ReadableStream;

    #[wasm_bindgen(js_name = WebTransportBidirectionalStream)]
    pub type WebTransportBidirectionalStream;
    #[wasm_bindgen(method, getter)]
    pub fn readable(this: &WebTransportBidirectionalStream) -> web_sys::ReadableStream;
    #[wasm_bindgen(method, getter)]
    pub fn writable(this: &WebTransportBidirectionalStream) -> web_sys::WritableStream;
}
