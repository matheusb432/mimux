//! Sends streamed uploads with `XMLHttpRequest`, the browser API that reports upload progress.

use js_sys::{Array, Promise, Uint8Array};
use num_traits::ToPrimitive as _;
use prost::Message;
use tonic::Status;
use wasm_bindgen::{JsCast as _, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Blob, Event, ProgressEvent, XmlHttpRequest, XmlHttpRequestResponseType};

use super::{StreamedUpload, UploadProgress, decode_unary_response};
use crate::{MimuxClient, RpcError};

const GRPC_WEB_REQUEST_HEADERS: [(&str, &str); 3] = [
    ("content-type", "application/grpc-web+proto"),
    ("accept", "application/grpc-web+proto"),
    ("x-grpc-web", "1"),
];

impl MimuxClient {
    /// Sends `data` as the upload's file bytes, so the browser reads them from the file while
    /// sending, and reports progress as the request body leaves the browser.
    pub async fn send_streamed_upload<Response: Message + Default>(
        &self,
        upload: &StreamedUpload<Response>,
        data: &Blob,
        on_progress: impl FnMut(UploadProgress) + 'static,
    ) -> Result<Response, RpcError> {
        if data.size().to_u64() != Some(upload.data_size_bytes()) {
            return Err(RpcError::from_status(&Status::invalid_argument(
                "upload data size differs from its request",
            )));
        }
        let destination = self.route.destination();
        let url = format!(
            "{}{}",
            destination.browser_endpoint()?,
            upload.method_path()
        );
        let timeout = upload.timeout();
        let unlock = self.route.unlock();
        let mut pending = PendingUpload::send(
            &url,
            destination.authorization(),
            unlock.as_ref(),
            upload.prefix(),
            data,
            timeout,
            on_progress,
        )
        .map_err(|_| unavailable())?;
        let outcome = JsFuture::from(pending.completion.clone()).await;
        pending.settled = true;
        if let Err(event) = outcome {
            return Err(failure(&event));
        }
        let http_status = pending.request.status().map_err(|_| unavailable())?;
        let header_lines = pending
            .request
            .get_all_response_headers()
            .map_err(|_| unavailable())?;
        let body = pending
            .request
            .response()
            .map(|buffer| Uint8Array::new(&buffer).to_vec())
            .map_err(|_| unavailable())?;
        let response = decode_unary_response(http_status, &header_lines, &body);
        if let Err(error) = &response
            && error.is_device_locked()
        {
            self.route.report_device_locked(destination.endpoint());
        }
        response
    }
}

/// Aborts the request if its future is dropped before the browser settles it.
struct PendingUpload {
    request: XmlHttpRequest,
    completion: Promise,
    _progress: Closure<dyn FnMut(ProgressEvent)>,
    settled: bool,
}

impl PendingUpload {
    fn send(
        url: &str,
        authorization: Option<&http::HeaderValue>,
        unlock: Option<&http::HeaderValue>,
        prefix: &[u8],
        data: &Blob,
        timeout: std::time::Duration,
        mut on_progress: impl FnMut(UploadProgress) + 'static,
    ) -> Result<Self, JsValue> {
        let request = XmlHttpRequest::new()?;
        request.open_with_async("POST", url, true)?;
        request.set_with_credentials(true);
        request.set_timeout(u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX));
        request.set_response_type(XmlHttpRequestResponseType::Arraybuffer);
        for (name, value) in GRPC_WEB_REQUEST_HEADERS {
            request.set_request_header(name, value)?;
        }
        if let Some(authorization) = authorization.and_then(|value| value.to_str().ok()) {
            request.set_request_header("authorization", authorization)?;
        }
        if let Some(unlock) = unlock.and_then(|value| value.to_str().ok()) {
            request.set_request_header(mimux_wire::device_lock::UNLOCK_HEADER, unlock)?;
        }
        let progress = Closure::<dyn FnMut(ProgressEvent)>::new(move |event: ProgressEvent| {
            if !event.length_computable() {
                return;
            }
            if let (Some(sent_bytes), Some(total_bytes)) =
                (event.loaded().to_u64(), event.total().to_u64())
            {
                on_progress(UploadProgress::new(sent_bytes, total_bytes));
            }
        });
        request
            .upload()?
            .set_onprogress(Some(progress.as_ref().unchecked_ref()));
        let completion = Promise::new(&mut |resolve, reject| {
            request.set_onload(Some(&resolve));
            request.set_onerror(Some(&reject));
            request.set_ontimeout(Some(&reject));
            request.set_onabort(Some(&reject));
        });
        let body = Blob::new_with_blob_sequence(&Array::of2(&Uint8Array::from(prefix), data))?;
        request.send_with_opt_blob(Some(&body))?;
        Ok(Self {
            request,
            completion,
            _progress: progress,
            settled: false,
        })
    }
}

impl Drop for PendingUpload {
    fn drop(&mut self) {
        if let Ok(upload) = self.request.upload() {
            upload.set_onprogress(None);
        }
        if !self.settled {
            let _ = self.request.abort();
        }
    }
}

fn failure(event: &JsValue) -> RpcError {
    let timed_out = event
        .dyn_ref::<Event>()
        .is_some_and(|event| event.type_() == "timeout");
    if timed_out {
        RpcError::from_status(&Status::deadline_exceeded("the upload timed out"))
    } else {
        unavailable()
    }
}

fn unavailable() -> RpcError {
    RpcError::from_status(&Status::unavailable("the upload request failed"))
}
