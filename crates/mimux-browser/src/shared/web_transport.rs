//! WebTransport without a protocol: the browser bindings, opening a session whose certificates
//! the caller pins, bounded waits, and streams of length-prefixed frames under the caps the
//! caller's protocol sets. It keeps no state of its own, so the main session to the box the app
//! calls and the home phone's session stay apart.

use std::{cell::Cell, mem::DropGuard, rc::Rc};

use bytes::{Bytes, BytesMut};
use futures_util::StreamExt as _;
use mimux_wire::streaming::{decode_frame, encode_frame};
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::ReadableStreamDefaultReader;

pub(crate) use self::bindings::{WebTransport, WebTransportBidirectionalStream};

mod bindings;

/// Why a WebTransport step failed.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub(crate) enum WebTransportError {
    #[error("the WebTransport connection failed")]
    Network,
    #[error("the WebTransport connection timed out")]
    TimedOut,
    #[error("a stream frame is longer than its protocol allows")]
    FrameTooLarge,
    #[error("the stream receive buffer is full")]
    ReceiveBufferFull,
    #[error("the stream ended inside a frame")]
    Truncated,
    #[error("the stream send buffer is full or closed")]
    SendBufferFull,
}

/// Whether a stream read's result says the stream ended.
fn read_done(result: &JsValue) -> Result<bool, WebTransportError> {
    Ok(js_sys::Reflect::get(result, &JsValue::from_str("done"))
        .map_err(network_error)?
        .as_bool()
        == Some(true))
}

fn network_error(_: impl std::fmt::Debug) -> WebTransportError {
    WebTransportError::Network
}

/// Whether this page can open WebTransport sessions: a secure context whose browser has the API.
pub(crate) fn available() -> bool {
    web_sys::window().is_some_and(|window| {
        window.is_secure_context()
            && js_sys::Reflect::has(&window, &JsValue::from_str("WebTransport")).unwrap_or(false)
    })
}

/// Starts a session to `url` that accepts only a certificate whose SHA-256 hash is one of
/// `certificate_hashes`; it is ready once [`WebTransport::ready`] resolves.
pub(crate) fn connect<'hash>(
    url: &str,
    certificate_hashes: impl IntoIterator<Item = &'hash [u8]>,
) -> Result<WebTransport, WebTransportError> {
    let hashes = js_sys::Array::new();
    for bytes in certificate_hashes {
        let hash = js_sys::Object::new();
        js_sys::Reflect::set(&hash, &"algorithm".into(), &"sha-256".into())
            .map_err(network_error)?;
        js_sys::Reflect::set(&hash, &"value".into(), &js_sys::Uint8Array::from(bytes))
            .map_err(network_error)?;
        hashes.push(&hash);
    }
    let options = js_sys::Object::new();
    js_sys::Reflect::set(&options, &"serverCertificateHashes".into(), &hashes)
        .map_err(network_error)?;
    WebTransport::new_with_options(url, &options).map_err(network_error)
}

/// Waits for `future` at most `timeout_ms`, failing with `timed_out` after that.
pub(crate) async fn bounded<T, E>(
    future: impl std::future::Future<Output = Result<T, E>>,
    timeout_ms: u64,
    timed_out: impl FnOnce() -> E,
) -> Result<T, E> {
    let timeout =
        gloo_timers::future::TimeoutFuture::new(u32::try_from(timeout_ms).unwrap_or(u32::MAX));
    futures_util::pin_mut!(future, timeout);
    match futures_util::future::select(future, timeout).await {
        futures_util::future::Either::Left((result, _)) => result,
        futures_util::future::Either::Right(_) => Err(timed_out()),
    }
}

/// Creates a stream on `transport`, bounded since a connection that stopped answering never does.
pub(crate) async fn create_stream(
    transport: &WebTransport,
    timeout_ms: u64,
) -> Result<WebTransportBidirectionalStream, WebTransportError> {
    let creation = transport.create_bidirectional_stream();
    let unclaimed = DropGuard::new(creation.clone(), close_unclaimed_stream);
    let created = bounded(
        async {
            JsFuture::from(creation)
                .await
                .map_err(network_error)?
                .dyn_into::<WebTransportBidirectionalStream>()
                .map_err(network_error)
        },
        timeout_ms,
        || WebTransportError::TimedOut,
    )
    .await?;
    let _claimed = DropGuard::dismiss(unclaimed);
    Ok(created)
}

/// Closes the stream `creation` yields once the browser hands it over, for a caller that stopped
/// waiting, so it does not stay open on the session and count against its streams.
fn close_unclaimed_stream(creation: js_sys::Promise) {
    wasm_bindgen_futures::spawn_local(async move {
        let Ok(stream) = JsFuture::from(creation)
            .await
            .and_then(JsValue::dyn_into::<WebTransportBidirectionalStream>)
        else {
            return;
        };
        let cancel = stream.readable().cancel();
        let abort = stream.writable().abort();
        let _ = JsFuture::from(cancel).await;
        let _ = JsFuture::from(abort).await;
    });
}

/// The caps of one protocol's frames: the longest frame, and how many bytes may wait to be sent.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FrameLimits {
    pub(crate) frame_bytes_max: usize,
    pub(crate) queue_bytes_max: usize,
}

impl FrameLimits {
    /// The most a stream buffers while a frame arrives: two frames.
    const fn receive_bytes_max(self) -> usize {
        self.frame_bytes_max.saturating_mul(2)
    }
}

/// Queues frames for a stream's writer, refusing them once the queue is full or the stream closed.
#[derive(Clone)]
pub(crate) struct FrameSender {
    queue: futures_channel::mpsc::UnboundedSender<Bytes>,
    queued_bytes: Rc<Cell<usize>>,
    closed: Rc<Cell<bool>>,
    limits: FrameLimits,
}

impl FrameSender {
    pub(crate) fn send(&self, payload: &[u8]) -> Result<(), WebTransportError> {
        let mut frame = BytesMut::new();
        encode_frame(payload, &mut frame, self.limits.frame_bytes_max)
            .map_err(|_| WebTransportError::SendBufferFull)?;
        let queued_bytes = self.queued_bytes.get().saturating_add(frame.len());
        if self.closed.get() || queued_bytes > self.limits.queue_bytes_max {
            return Err(WebTransportError::SendBufferFull);
        }
        self.queued_bytes.set(queued_bytes);
        self.queue
            .unbounded_send(frame.freeze())
            .map_err(network_error)
    }

    pub(crate) fn is_open(&self) -> bool {
        !self.closed.get()
    }
}

/// A bidirectional stream of length-prefixed frames; dropping it cancels both directions.
pub(crate) struct FramedStream {
    pub(crate) sender: FrameSender,
    reader: ReadableStreamDefaultReader,
    writer: web_sys::WritableStreamDefaultWriter,
    writer_abort: futures_util::future::AbortHandle,
    buffer: BytesMut,
    limits: FrameLimits,
}

impl FramedStream {
    /// Starts `stream`'s writer, which sends the frames [`Self::sender`] queues in order.
    pub(crate) fn start(
        stream: &WebTransportBidirectionalStream,
        limits: FrameLimits,
    ) -> Result<Self, WebTransportError> {
        let reader = stream
            .readable()
            .get_reader()
            .dyn_into::<ReadableStreamDefaultReader>()
            .map_err(network_error)?;
        let writer = stream.writable().get_writer().map_err(network_error)?;
        let (queue, receiver) = futures_channel::mpsc::unbounded::<Bytes>();
        let sender = FrameSender {
            queue,
            queued_bytes: Rc::new(Cell::new(0)),
            closed: Rc::new(Cell::new(false)),
            limits,
        };
        let (writer_abort, registration) = futures_util::future::AbortHandle::new_pair();
        let output = writer.clone();
        let input = reader.clone();
        let queued_bytes = sender.queued_bytes.clone();
        let closed = sender.closed.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let _ = futures_util::future::Abortable::new(
                write_frames(receiver, output, input, queued_bytes, closed),
                registration,
            )
            .await;
        });
        Ok(Self {
            sender,
            reader,
            writer,
            writer_abort,
            buffer: BytesMut::new(),
            limits,
        })
    }

    /// None once the other end finished the stream between frames.
    fn ended(&self) -> Result<Option<Bytes>, WebTransportError> {
        if self.buffer.is_empty() {
            Ok(None)
        } else {
            Err(WebTransportError::Truncated)
        }
    }

    /// The next frame's payload, or none once the other end finished the stream between frames.
    pub(crate) async fn next(&mut self) -> Result<Option<Bytes>, WebTransportError> {
        loop {
            if let Some(payload) = decode_frame(&mut self.buffer, self.limits.frame_bytes_max)
                .map_err(|_| WebTransportError::FrameTooLarge)?
            {
                return Ok(Some(payload));
            }
            let result = JsFuture::from(self.reader.read())
                .await
                .map_err(network_error)?;
            if read_done(&result)? {
                return self.ended();
            }
            let chunk = js_sys::Reflect::get(&result, &JsValue::from_str("value"))
                .map_err(network_error)?;
            let chunk = js_sys::Uint8Array::new(&chunk);
            let start = self.buffer.len();
            let end = start.saturating_add(chunk.length() as usize);
            if end > self.limits.receive_bytes_max() {
                return Err(WebTransportError::ReceiveBufferFull);
            }
            self.buffer.resize(end, 0);
            chunk.copy_to(&mut self.buffer[start..]);
        }
    }
}

impl Drop for FramedStream {
    fn drop(&mut self) {
        self.sender.closed.set(true);
        self.writer_abort.abort();
        let cancel = self.reader.cancel();
        let abort = self.writer.abort();
        wasm_bindgen_futures::spawn_local(async move {
            let _ = JsFuture::from(cancel).await;
            let _ = JsFuture::from(abort).await;
        });
    }
}

async fn write_frames(
    mut receiver: futures_channel::mpsc::UnboundedReceiver<Bytes>,
    writer: web_sys::WritableStreamDefaultWriter,
    reader: ReadableStreamDefaultReader,
    queued_bytes: Rc<Cell<usize>>,
    closed: Rc<Cell<bool>>,
) {
    while let Some(frame) = receiver.next().await {
        let bytes = js_sys::Uint8Array::from(frame.as_ref());
        if JsFuture::from(writer.write_with_chunk(&bytes))
            .await
            .is_err()
        {
            break;
        }
        queued_bytes.set(queued_bytes.get().saturating_sub(frame.len()));
    }
    closed.set(true);
    let _ = JsFuture::from(reader.cancel()).await;
}
