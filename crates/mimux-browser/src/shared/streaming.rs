//! One authenticated WebTransport session, with an independent stream per subscription.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use bytes::BytesMut;
use futures_util::{
    FutureExt as _, StreamExt as _,
    future::{LocalBoxFuture, Shared},
};
use mimux_client::MimuxClient;
use mimux_wire::{
    pb,
    streaming::{FRAME_BYTES_MAX, QUEUE_BYTES_MAX, StreamMessage, decode_frame},
};
use prost::Message as _;
use tonic::Status;
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::ReadableStreamDefaultReader;

use self::bindings::{WebTransport, WebTransportBidirectionalStream};
mod bindings;

type SessionFuture = Shared<LocalBoxFuture<'static, Result<WebTransport, Status>>>;
thread_local! {
    static SESSION: RefCell<Option<(u64, SessionFuture)>> = const { RefCell::new(None) };
    static GENERATION: Cell<u64> = const { Cell::new(0) };
}

fn network_error(_: impl std::fmt::Debug) -> Status {
    Status::unavailable("The WebTransport connection failed.")
}

async fn bounded<T>(
    future: impl std::future::Future<Output = Result<T, Status>>,
) -> Result<T, Status> {
    let timeout = gloo_timers::future::TimeoutFuture::new(5000);
    futures_util::pin_mut!(future, timeout);
    match futures_util::future::select(future, timeout).await {
        futures_util::future::Either::Left((result, _)) => result,
        futures_util::future::Either::Right(_) => Err(Status::deadline_exceeded(
            "The WebTransport connection timed out.",
        )),
    }
}

fn forget_session(generation: u64) {
    SESSION.with(|slot| {
        if slot
            .borrow()
            .as_ref()
            .is_some_and(|(current, _)| *current == generation)
        {
            slot.take();
        }
    });
}

async fn session(client: MimuxClient) -> Result<WebTransport, Status> {
    let (generation, future) = SESSION.with(|slot| {
        if let Some(session) = slot.borrow().as_ref() {
            return session.clone();
        }
        let generation = GENERATION.with(|value| {
            let next = value.get().wrapping_add(1);
            value.set(next);
            next
        });
        let future = async move {
            let bootstrap = client
                .connections()
                .open_stream_connection(mimux_client::request(pb::OpenStreamConnectionRequest {}))
                .await?
                .into_inner();
            let hashes = js_sys::Array::new();
            for bytes in bootstrap.certificate_hashes {
                let hash = js_sys::Object::new();
                js_sys::Reflect::set(&hash, &"algorithm".into(), &"sha-256".into())
                    .map_err(network_error)?;
                js_sys::Reflect::set(
                    &hash,
                    &"value".into(),
                    &js_sys::Uint8Array::from(bytes.as_slice()),
                )
                .map_err(network_error)?;
                hashes.push(&hash);
            }
            let options = js_sys::Object::new();
            js_sys::Reflect::set(&options, &"serverCertificateHashes".into(), &hashes)
                .map_err(network_error)?;
            let transport =
                WebTransport::new_with_options(&bootstrap.url, &options).map_err(network_error)?;
            let closed = transport.closed();
            wasm_bindgen_futures::spawn_local(async move {
                let _ = JsFuture::from(closed).await;
                forget_session(generation);
            });
            if let Err(error) = bounded(async {
                JsFuture::from(transport.ready())
                    .await
                    .map_err(network_error)?;
                Ok(())
            })
            .await
            {
                transport.close();
                return Err(error);
            }
            Ok(transport)
        }
        .boxed_local()
        .shared();
        *slot.borrow_mut() = Some((generation, future.clone()));
        (generation, future)
    });
    let result = future.await;
    if result.is_err() {
        forget_session(generation);
    }
    result
}

#[derive(Clone)]
pub(crate) struct StreamSender {
    queue: futures_channel::mpsc::UnboundedSender<Vec<u8>>,
    queued_bytes: Rc<Cell<usize>>,
    closed: Rc<Cell<bool>>,
}

impl StreamSender {
    pub(crate) fn send(&self, bytes: &[u8]) -> Result<(), Status> {
        let encoded = StreamMessage::binary(bytes.to_vec()).encode();
        let length = encoded.len();
        if length > FRAME_BYTES_MAX
            || self.closed.get()
            || self.queued_bytes.get().saturating_add(length + 4) > QUEUE_BYTES_MAX
        {
            return Err(Status::resource_exhausted(
                "The stream send buffer is full or closed.",
            ));
        }
        let mut packet = Vec::with_capacity(length + 4);
        packet.extend_from_slice(&u32::try_from(length).map_err(network_error)?.to_be_bytes());
        packet.extend_from_slice(&encoded);
        self.queued_bytes
            .set(self.queued_bytes.get() + packet.len());
        self.queue.unbounded_send(packet).map_err(network_error)
    }

    pub(crate) fn is_open(&self) -> bool {
        !self.closed.get()
    }
}

pub(crate) struct BrowserStream {
    pub(crate) sender: StreamSender,
    reader: ReadableStreamDefaultReader,
    writer: web_sys::WritableStreamDefaultWriter,
    writer_abort: futures_util::future::AbortHandle,
    buffer: BytesMut,
}

impl BrowserStream {
    pub(crate) async fn open(
        client: MimuxClient,
        request: pb::stream_open::Request,
    ) -> Result<Self, Status> {
        let transport = session(client).await?;
        let stream = bounded(async {
            JsFuture::from(transport.create_bidirectional_stream())
                .await
                .map_err(network_error)?
                .dyn_into::<WebTransportBidirectionalStream>()
                .map_err(network_error)
        })
        .await?;
        let reader = stream
            .readable()
            .get_reader()
            .dyn_into::<ReadableStreamDefaultReader>()
            .map_err(network_error)?;
        let writer = stream.writable().get_writer().map_err(network_error)?;
        let (queue, receiver) = futures_channel::mpsc::unbounded::<Vec<u8>>();
        let sender = StreamSender {
            queue,
            queued_bytes: Rc::new(Cell::new(0)),
            closed: Rc::new(Cell::new(false)),
        };
        let (writer_abort, registration) = futures_util::future::AbortHandle::new_pair();
        let output = writer.clone();
        let input = reader.clone();
        let queued_bytes = sender.queued_bytes.clone();
        let closed = sender.closed.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let _ = futures_util::future::Abortable::new(
                write_packets(receiver, output, input, queued_bytes, closed),
                registration,
            )
            .await;
        });
        let stream = Self {
            sender,
            reader,
            writer,
            writer_abort,
            buffer: BytesMut::new(),
        };
        stream.sender.send(
            &pb::StreamOpen {
                request: Some(request),
            }
            .encode_to_vec(),
        )?;
        Ok(stream)
    }

    pub(crate) async fn next(&mut self) -> Result<Option<Vec<u8>>, Status> {
        loop {
            if let Some(message) = decode_frame(&mut self.buffer)
                .map_err(|_| Status::data_loss("Invalid stream frame."))?
            {
                return message_payload(message);
            }
            let result = JsFuture::from(self.reader.read())
                .await
                .map_err(network_error)?;
            if js_sys::Reflect::get(&result, &JsValue::from_str("done"))
                .map_err(network_error)?
                .as_bool()
                == Some(true)
            {
                return stream_end(&self.buffer);
            }
            let chunk = js_sys::Reflect::get(&result, &JsValue::from_str("value"))
                .map_err(network_error)?;
            let chunk = js_sys::Uint8Array::new(&chunk);
            if self.buffer.len().saturating_add(chunk.length() as usize) > FRAME_BYTES_MAX * 2 {
                return Err(Status::resource_exhausted(
                    "The stream receive buffer is full.",
                ));
            }
            self.buffer.extend_from_slice(&chunk.to_vec());
        }
    }
}

impl Drop for BrowserStream {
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

pub(crate) struct Updates<T> {
    stream: BrowserStream,
    message: std::marker::PhantomData<T>,
}
impl<T: prost::Message + Default> Updates<T> {
    pub(crate) async fn open(
        client: MimuxClient,
        request: pb::stream_open::Request,
    ) -> Result<Self, Status> {
        Ok(Self {
            stream: BrowserStream::open(client, request).await?,
            message: std::marker::PhantomData,
        })
    }
    pub(crate) async fn message(&mut self) -> Result<Option<T>, Status> {
        self.stream
            .next()
            .await?
            .map(|bytes| {
                T::decode(bytes.as_slice()).map_err(|_| Status::data_loss("Invalid stream update."))
            })
            .transpose()
    }
}

async fn write_packets(
    mut receiver: futures_channel::mpsc::UnboundedReceiver<Vec<u8>>,
    writer: web_sys::WritableStreamDefaultWriter,
    reader: ReadableStreamDefaultReader,
    queued_bytes: Rc<Cell<usize>>,
    closed: Rc<Cell<bool>>,
) {
    while let Some(packet) = receiver.next().await {
        let bytes = js_sys::Uint8Array::from(packet.as_slice());
        if JsFuture::from(writer.write_with_chunk(&bytes))
            .await
            .is_err()
        {
            break;
        }
        queued_bytes.set(queued_bytes.get().saturating_sub(packet.len()));
    }
    closed.set(true);
    let _ = JsFuture::from(reader.cancel()).await;
}

fn message_payload(message: StreamMessage) -> Result<Option<Vec<u8>>, Status> {
    match message {
        StreamMessage::Binary(bytes) => Ok(Some(bytes.to_vec())),
        StreamMessage::Close(_) => Ok(None),
        StreamMessage::Error(error) => Err(Status::with_details(
            tonic::Code::from_i32(error.code),
            error.message,
            error.details.into(),
        )),
    }
}

fn stream_end(buffer: &[u8]) -> Result<Option<Vec<u8>>, Status> {
    if buffer.is_empty() {
        Ok(None)
    } else {
        Err(Status::data_loss("Truncated stream frame."))
    }
}
