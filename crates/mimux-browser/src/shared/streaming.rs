//! One authenticated WebTransport session, with an independent stream per subscription.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use bytes::Bytes;
use futures_util::{
    FutureExt as _,
    future::{LocalBoxFuture, Shared},
};
use mimux_client::MimuxClient;
use mimux_models::{GatewayMachine, connections::client_event::SessionUnresponsiveCause};
use mimux_transport::{Millis, limits::STREAM_CONNECTION_OPEN_TIMEOUT_MS};
use mimux_wire::{
    feed_fingerprint::FeedFingerprint,
    feed_frames::{DecodeFeedFrameError, FeedCompression, FeedFrameDecoder},
    pb,
    streaming::{FRAME_BYTES_MAX, QUEUE_BYTES_MAX},
};
use prost::Message as _;
use tonic::Status;
use wasm_bindgen_futures::JsFuture;

use self::{
    open_session::{OpenSession, wake},
    reconnect_backoff::SessionOpenBackoff,
    session_cache::{SessionAttempt, SessionCache, StreamMiss},
};
pub(crate) use self::{
    session_cache::{SessionGeneration, SessionSince, StreamOpener},
    session_reach::SessionReach,
};
use crate::shared::{
    deadline::{self, TimedOut, within},
    foreground::now_ms,
    web_transport::{
        FrameLimits, FrameSender, FramedStream, WebTransport, WebTransportBidirectionalStream,
        WebTransportError,
    },
};
pub(crate) mod going_down;
mod heartbeat;
pub(crate) mod held_feed;
mod open_session;
pub(crate) mod reconnect_backoff;
mod session_cache;
mod session_reach;
pub(crate) mod stream_hold;
pub(crate) mod visible_feed;

type SessionFuture = Shared<LocalBoxFuture<'static, Result<StreamSession, Status>>>;
thread_local! {
    static SESSION: RefCell<SessionCache<SessionConnection>> = const { RefCell::new(SessionCache::new()) };
    static OPEN_BACKOFF: Cell<SessionOpenBackoff> = Cell::new(SessionOpenBackoff::default());
    static REACH: Cell<SessionReach> = Cell::new(SessionReach::default());
    /// The session whose transport is ready, and who waits for it to close.
    static OPEN_SESSION: RefCell<OpenSession> = const { RefCell::new(OpenSession::new()) };
}

fn update_open_backoff(update: impl FnOnce(&mut SessionOpenBackoff)) {
    OPEN_BACKOFF.with(|cell| {
        let mut backoff = cell.get();
        update(&mut backoff);
        cell.set(backoff);
    });
}

fn update_reach(update: impl FnOnce(&mut SessionReach)) {
    REACH.with(|cell| {
        let mut reach = cell.get();
        update(&mut reach);
        cell.set(reach);
    });
}

/// Notes a session that did not open, `answered` once the box replied to its request.
fn note_open_failure(answered: bool) {
    update_open_backoff(|backoff| backoff.record_failure(now_ms()));
    if !answered {
        update_reach(SessionReach::record_unanswered);
    }
}

/// Whether stream sessions reach the box the app calls, for a failure to say what to do.
pub(crate) fn session_reach() -> SessionReach {
    if webtransport_available() {
        REACH.with(Cell::get)
    } else {
        SessionReach::Unsupported
    }
}

/// Lets the next subscription try a failed session again at once, as when the page returns or the
/// network comes back.
pub(crate) fn retry_session_soon() {
    update_open_backoff(SessionOpenBackoff::retry_now);
}

/// Stops the open session's heartbeat while the page is hidden, when its timers stop or slow down,
/// and records a session open the page leaves pending.
pub(crate) fn page_hidden() {
    crate::shared::client_events::record_session_open_pending_at_hide();
    heartbeat::page_hidden();
}

/// Asks the open session's server at once whether it still answers, as when the page returns.
pub(crate) fn page_shown() {
    SESSION.with(|slot| slot.borrow_mut().mark_returned());
    heartbeat::page_shown();
}

/// Whether a stream session to the computer is open, whose loss [`session_closed`] reports.
pub(crate) fn is_session_open() -> bool {
    open_session_generation().is_some()
}

/// The open stream session, to compare a later one with through [`session_since`].
pub(crate) fn open_session_generation() -> Option<SessionGeneration> {
    OPEN_SESSION.with(|open| open.borrow().generation())
}

/// How the open stream session relates to `earlier`, the one [`open_session_generation`] named.
pub(crate) fn session_since(earlier: Option<SessionGeneration>) -> SessionSince {
    SessionSince::new(earlier, open_session_generation())
}

/// Resolves when the open session closes; without one, it never resolves.
pub(crate) fn session_closed() -> impl std::future::Future<Output = ()> {
    let receiver = OPEN_SESSION.with(|open| open.borrow_mut().wait_closed());
    async move {
        if let Some(receiver) = receiver
            && receiver.await.is_ok()
        {
            return;
        }
        std::future::pending::<()>().await;
    }
}

/// Resolves when a stream session opens after this call, including after the app moves to another
/// box.
pub(crate) fn session_opened() -> impl std::future::Future<Output = ()> {
    let receiver = OPEN_SESSION.with(|open| open.borrow_mut().wait_opened());
    async move {
        if receiver.await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

fn mark_session_open(generation: SessionGeneration) {
    SESSION.with(|slot| slot.borrow_mut().mark_opened(generation));
    wake(OPEN_SESSION.with(|open| open.borrow_mut().open(generation)));
}

fn mark_session_closed(generation: SessionGeneration) {
    wake(OPEN_SESSION.with(|open| open.borrow_mut().close(generation)));
}

/// Pages without WebTransport skip stream session requests.
pub(crate) fn webtransport_available() -> bool {
    crate::shared::web_transport::available()
}

/// The caps of the servers' stream frames.
const SERVER_FRAME_LIMITS: FrameLimits = FrameLimits {
    frame_bytes_max: FRAME_BYTES_MAX,
    queue_bytes_max: QUEUE_BYTES_MAX,
};

/// The status a stream reports for a failure of the WebTransport layer beneath it.
fn transport_status(error: WebTransportError) -> Status {
    match error {
        WebTransportError::Network => Status::unavailable("The WebTransport connection failed."),
        WebTransportError::TimedOut => {
            Status::deadline_exceeded("The WebTransport connection timed out.")
        }
        WebTransportError::FrameTooLarge => Status::data_loss("Invalid stream frame."),
        WebTransportError::ReceiveBufferFull => {
            Status::resource_exhausted("The stream receive buffer is full.")
        }
        WebTransportError::Truncated => Status::data_loss("Truncated stream frame."),
        WebTransportError::SendBufferFull => {
            Status::resource_exhausted("The stream send buffer is full or closed.")
        }
    }
}

#[derive(Clone)]
struct StreamSession {
    generation: SessionGeneration,
    transport: WebTransport,
    /// The box the session reached, which an absent host in its streams names.
    gateway: GatewayMachine,
    /// What feed streams on the session may ask for, as the server offered.
    feed_compression: FeedCompression,
}

struct SessionConnection {
    future: SessionFuture,
    abort: futures_util::future::AbortHandle,
    transport: Rc<RefCell<Option<WebTransport>>>,
}

impl SessionConnection {
    fn start(client: MimuxClient, generation: SessionGeneration) -> Self {
        crate::shared::client_events::note_session_opening(generation, &client.gateway_machine());
        let transport = Rc::new(RefCell::new(None));
        let opening_transport = Rc::clone(&transport);
        let answered = Rc::new(Cell::new(false));
        let opening_answered = Rc::clone(&answered);
        let (abort, registration) = futures_util::future::AbortHandle::new_pair();
        let future = async move {
            let opened = futures_util::future::Abortable::new(
                Box::pin(bounded(
                    open_session(client, generation, opening_transport, opening_answered),
                    STREAM_CONNECTION_OPEN_TIMEOUT_MS,
                )),
                registration,
            )
            .await;
            crate::shared::client_events::record_session_open(generation, &opened);
            match &opened {
                Ok(Ok(_)) => {
                    update_open_backoff(SessionOpenBackoff::record_success);
                    update_reach(SessionReach::record_opened);
                }
                Ok(Err(_)) => note_open_failure(answered.get()),
                // A replaced attempt says nothing about the connection.
                Err(_) => {}
            }
            opened
                .unwrap_or_else(|_| Err(Status::unavailable("The stream connection was replaced.")))
        }
        .boxed_local()
        .shared();
        let opening = future.clone();
        wasm_bindgen_futures::spawn_local(async move {
            if opening.await.is_err() {
                forget_session(generation);
            }
        });
        Self {
            future,
            abort,
            transport,
        }
    }

    fn close(self) {
        self.abort.abort();
        if let Some(transport) = self.transport.borrow_mut().take() {
            transport.close();
        }
    }
}

/// A subscription's place on the shared session, for one of its opener's attempts.
#[derive(Clone)]
pub(crate) struct StreamConnectionAttempt {
    place: SessionPlace,
    opener: StreamOpener,
}

#[derive(Clone)]
enum SessionPlace {
    /// Joined the shared session, open or opening.
    Joined {
        attempt: SessionAttempt,
        future: SessionFuture,
    },
    /// The shared session failed to open and waits before trying again at `retry_at`, so the
    /// stream is refused without a request.
    Refused { retry_at: Millis },
    /// This page cannot open sessions.
    Unavailable,
}

/// Why a stream did not open; none of these sent its open request.
#[derive(Debug)]
pub(crate) enum StreamOpenError {
    /// This page cannot open sessions, so trying again cannot help.
    Unsupported,
    /// The shared session waits before trying to open again at `retry_at`.
    Refused { retry_at: Millis },
    /// No session opened for the stream to ride on.
    Session(Status),
    /// The open session did not create the stream.
    Stream(Status),
}

impl From<StreamOpenError> for Status {
    fn from(error: StreamOpenError) -> Self {
        match error {
            StreamOpenError::Unsupported => {
                Self::unavailable("This page cannot open WebTransport sessions.")
            }
            StreamOpenError::Refused { .. } => {
                Self::unavailable("The stream connection is waiting to retry.")
            }
            StreamOpenError::Session(status) | StreamOpenError::Stream(status) => status,
        }
    }
}

impl StreamConnectionAttempt {
    /// Whether the session this attempt joined has yet to open or fail.
    pub(crate) fn is_session_opening(&self) -> bool {
        match &self.place {
            SessionPlace::Joined { future, .. } => future.peek().is_none(),
            SessionPlace::Refused { .. } | SessionPlace::Unavailable => false,
        }
    }

    /// Notes that this attempt's stream got no first frame by its opener's deadline, which may
    /// retire the session, as the session cache decides.
    pub(crate) fn report_stream_unanswered(&self) {
        self.report_stream_miss(StreamMiss::Unanswered(self.opener));
    }

    fn report_stream_miss(&self, miss: StreamMiss) {
        let SessionPlace::Joined { attempt, .. } = &self.place else {
            return;
        };
        let retired = SESSION.with(|slot| {
            slot.borrow_mut()
                .retire_after_unanswered_stream(*attempt, miss)
        });
        if let Some((retired, cause)) = retired {
            crate::shared::client_events::record_session_unresponsive(attempt.generation, cause);
            retired.close();
        }
    }

    /// Closes this attempt's session when nothing on it answered since the page returned, so a
    /// stream replacing one that missed its probe opens on a new connection at once.
    pub(crate) fn recover_if_silent_since_return(&self) {
        let SessionPlace::Joined { attempt, .. } = &self.place else {
            return;
        };
        let retired = SESSION.with(|slot| {
            slot.borrow_mut()
                .retire_silent_since_return(attempt.generation)
        });
        if let Some(retired) = retired {
            crate::shared::client_events::record_session_unresponsive(
                attempt.generation,
                SessionUnresponsiveCause::ReturnProbe,
            );
            retired.close();
        }
    }

    async fn session(&self) -> Result<StreamSession, StreamOpenError> {
        match &self.place {
            SessionPlace::Joined { attempt, future } => {
                let result = future.clone().await;
                if result.is_err() {
                    forget_session(attempt.generation);
                }
                result.map_err(StreamOpenError::Session)
            }
            SessionPlace::Refused { retry_at } => Err(StreamOpenError::Refused {
                retry_at: *retry_at,
            }),
            SessionPlace::Unavailable => Err(StreamOpenError::Unsupported),
        }
    }
}

fn network_error(_: impl std::fmt::Debug) -> Status {
    transport_status(WebTransportError::Network)
}

async fn bounded<T>(
    future: impl std::future::Future<Output = Result<T, Status>>,
    timeout_ms: u64,
) -> Result<T, Status> {
    deadline::bounded(future, timeout_ms, || {
        transport_status(WebTransportError::TimedOut)
    })
    .await
}

fn forget_session(generation: SessionGeneration) {
    mark_session_closed(generation);
    let retired = SESSION.with(|slot| slot.borrow_mut().retire(generation));
    if let Some(retired) = retired {
        retired.close();
    }
}

/// Closes the open session, so the server ends its streams at once rather than once the
/// connection idles out; the next subscription opens another.
pub(crate) fn close_session() {
    let retired = SESSION.with(|slot| slot.borrow_mut().clear());
    if let Some(retired) = retired {
        retired.close();
    }
}

pub(crate) fn shutdown() {
    let retired = SESSION.with(|slot| slot.borrow_mut().clear());
    if let Some(retired) = retired {
        retired.close();
    }
    OPEN_SESSION.with(|open| open.borrow_mut().forget());
    REACH.with(Cell::take);
}

/// Joins the shared session for one of `opener`'s attempts, starting the session when none is
/// open or opening and its backoff admits another attempt.
pub(crate) fn stream_connection(
    client: MimuxClient,
    opener: StreamOpener,
) -> StreamConnectionAttempt {
    let place = if webtransport_available() {
        join_session(client)
    } else {
        SessionPlace::Unavailable
    };
    StreamConnectionAttempt { place, opener }
}

fn join_session(client: MimuxClient) -> SessionPlace {
    SESSION.with(|slot| {
        let mut cache = slot.borrow_mut();
        if !cache.is_occupied()
            && let Some(retry_at) =
                OPEN_BACKOFF.with(|backoff| backoff.get().refuses_until(now_ms()))
        {
            return SessionPlace::Refused { retry_at };
        }
        let (attempt, connection) =
            cache.get_or_insert_with(|generation| SessionConnection::start(client, generation));
        SessionPlace::Joined {
            attempt,
            future: connection.future.clone(),
        }
    })
}

async fn open_session(
    client: MimuxClient,
    generation: SessionGeneration,
    opening_transport: Rc<RefCell<Option<WebTransport>>>,
    answered: Rc<Cell<bool>>,
) -> Result<StreamSession, Status> {
    // The bootstrap request starts at once, so it goes where the route leads now.
    let gateway = client.gateway_machine();
    let bootstrap = client
        .connections()
        .open_stream_connection(mimux_client::request(pb::OpenStreamConnectionRequest {}))
        .await?
        .into_inner();
    // Noted here, since a refused handshake closes the transport, which aborts this attempt before
    // its failure is seen.
    answered.set(true);
    update_reach(SessionReach::record_answered);
    crate::shared::client_events::note_session_bootstrapped(generation);
    crate::shared::wire_contract::report_server_contract(&bootstrap.wire_contract);
    let feed_compression = FeedCompression::offered(&bootstrap);
    let heartbeat_offered = bootstrap.connection_heartbeat;
    let transport = crate::shared::web_transport::connect(
        &bootstrap.url,
        bootstrap.certificate_hashes.iter().map(Vec::as_slice),
    )
    .map_err(transport_status)?;
    *opening_transport.borrow_mut() = Some(transport.clone());
    let closed = transport.closed();
    wasm_bindgen_futures::spawn_local(async move {
        crate::shared::client_events::record_session_end(generation, JsFuture::from(closed).await);
        forget_session(generation);
    });
    JsFuture::from(transport.ready())
        .await
        .map_err(network_error)?;
    wasm_bindgen_futures::spawn_local(going_down::follow_notices(
        transport.clone(),
        gateway.clone(),
    ));
    mark_session_open(generation);
    let session = StreamSession {
        generation,
        transport,
        gateway,
        feed_compression,
    };
    if heartbeat_offered {
        wasm_bindgen_futures::spawn_local(heartbeat::follow(session.clone()));
    }
    Ok(session)
}

/// Queues frames for one of the session's streams.
#[derive(Clone)]
pub(crate) struct StreamSender(FrameSender);

impl StreamSender {
    pub(crate) fn send(&self, payload: &[u8]) -> Result<(), Status> {
        self.0.send(payload).map_err(transport_status)
    }

    pub(crate) fn is_open(&self) -> bool {
        self.0.is_open()
    }
}

pub(crate) struct BrowserStream {
    pub(crate) sender: StreamSender,
    framed: FramedStream,
    session_generation: SessionGeneration,
    gateway: GatewayMachine,
    /// Whether the stream received its first frame.
    answered: bool,
}

impl BrowserStream {
    /// Opens a stream and sends its open request.
    pub(crate) async fn open(
        connection: StreamConnectionAttempt,
        request: pb::stream_open::Request,
    ) -> Result<Self, StreamOpenError> {
        Ok(Self::open_with(connection, request, FeedCompression::Off)
            .await?
            .0)
    }

    /// Opens a stream that asks for feed compression when `compression` and the session's server
    /// allow it, returning what it asked for.
    async fn open_with(
        connection: StreamConnectionAttempt,
        request: pb::stream_open::Request,
        compression: FeedCompression,
    ) -> Result<(Self, FeedCompression), StreamOpenError> {
        let session = connection.session().await?;
        let compression = if session.feed_compression.is_requested() {
            compression
        } else {
            FeedCompression::Off
        };
        let stream = match create_stream(&session).await {
            Ok(stream) => stream,
            Err(error) => {
                connection.report_stream_miss(StreamMiss::Creation);
                return Err(StreamOpenError::Stream(error));
            }
        };
        let started = Self::start(&session, &stream, request, compression)
            .map_err(StreamOpenError::Stream)?;
        Ok((started, compression))
    }

    /// Opens a stream on `session` itself, outside any subscription's attempt.
    async fn open_on(
        session: &StreamSession,
        request: pb::stream_open::Request,
    ) -> Result<Self, Status> {
        let stream = create_stream(session).await?;
        Self::start(session, &stream, request, FeedCompression::Off)
    }

    /// Starts `stream`'s writer and sends its opening request.
    fn start(
        session: &StreamSession,
        stream: &WebTransportBidirectionalStream,
        request: pb::stream_open::Request,
        compression: FeedCompression,
    ) -> Result<Self, Status> {
        let framed = FramedStream::start(stream, SERVER_FRAME_LIMITS).map_err(transport_status)?;
        let stream = Self {
            sender: StreamSender(framed.sender.clone()),
            framed,
            session_generation: session.generation,
            gateway: session.gateway.clone(),
            answered: false,
        };
        stream.sender.send(
            &pb::StreamOpen {
                request: Some(request),
                feed_compression: compression.is_requested(),
            }
            .encode_to_vec(),
        )?;
        Ok(stream)
    }

    /// The box whose own sessions the stream names with no host.
    pub(crate) const fn gateway(&self) -> &GatewayMachine {
        &self.gateway
    }

    pub(crate) async fn next(&mut self) -> Result<Option<Bytes>, Status> {
        let payload = self.framed.next().await.map_err(transport_status)?;
        if payload.is_some() {
            let first = !std::mem::replace(&mut self.answered, true);
            let generation = self.session_generation;
            SESSION.with(|slot| slot.borrow_mut().received(generation, first));
        }
        Ok(payload)
    }
}

pub(crate) struct Updates<T> {
    stream: BrowserStream,
    decoder: FeedFrameDecoder,
    first_message: Option<FeedUpdate<T>>,
}

/// One decoded update with the fingerprint and length of its encoded message, as it was before
/// any feed frame compression.
pub(crate) struct FeedUpdate<T> {
    pub(crate) message: T,
    pub(crate) fingerprint: FeedFingerprint,
    pub(crate) encoded_bytes: usize,
}

impl<T: prost::Message + Default> FeedUpdate<T> {
    fn decode(update: Bytes) -> Result<Self, Status> {
        let fingerprint = FeedFingerprint::from_encoded(&update);
        let encoded_bytes = update.len();
        let message = T::decode(update).map_err(|_| Status::data_loss("Invalid stream update."))?;
        Ok(Self {
            message,
            fingerprint,
            encoded_bytes,
        })
    }
}
impl<T: prost::Message + Default> Updates<T> {
    /// Opens `opener`'s stream for `request` and waits for its first update.
    pub(crate) async fn open(
        client: MimuxClient,
        opener: StreamOpener,
        request: pb::stream_open::Request,
    ) -> Result<Self, Status> {
        Self::open_with_timeout(client, opener, request, STREAM_CONNECTION_OPEN_TIMEOUT_MS).await
    }

    pub(crate) async fn open_with_timeout(
        client: MimuxClient,
        opener: StreamOpener,
        request: pb::stream_open::Request,
        timeout_ms: u64,
    ) -> Result<Self, Status> {
        if let Some(released) = stream_hold::held_streams_released() {
            released.await;
        }
        let connection = stream_connection(client, opener);
        let opening = async {
            let (mut stream, compression) = BrowserStream::open_with(
                connection.clone(),
                request,
                FeedCompression::StreamDeflate,
            )
            .await?;
            let mut decoder = FeedFrameDecoder::new(compression);
            let first = stream.next().await?.ok_or_else(|| {
                Status::unavailable("The subscription ended before its initial update.")
            })?;
            let first_message = decoder
                .decode_encoded(first)
                .map_err(invalid_update)
                .and_then(FeedUpdate::decode)?;
            Ok::<_, Status>(Self {
                stream,
                decoder,
                first_message: Some(first_message),
            })
        };
        within(timeout_ms, opening)
            .await
            .unwrap_or_else(|TimedOut| {
                connection.report_stream_unanswered();
                Err(Status::deadline_exceeded(
                    "The subscription did not answer in time.",
                ))
            })
    }
    /// The box whose own sessions the updates name with no host.
    pub(crate) const fn gateway(&self) -> &GatewayMachine {
        self.stream.gateway()
    }

    pub(crate) async fn message(&mut self) -> Result<Option<T>, Status> {
        Ok(self.update().await?.map(|update| update.message))
    }

    pub(crate) async fn update(&mut self) -> Result<Option<FeedUpdate<T>>, Status> {
        if let Some(update) = self.first_message.take() {
            return Ok(Some(update));
        }
        let Some(frame) = self.stream.next().await? else {
            return Ok(None);
        };
        self.decoder
            .decode_encoded(frame)
            .map_err(invalid_update)
            .and_then(FeedUpdate::decode)
            .map(Some)
    }
}

/// Creates a stream on `session`, bounded since a connection that stopped answering never does.
async fn create_stream(session: &StreamSession) -> Result<WebTransportBidirectionalStream, Status> {
    crate::shared::web_transport::create_stream(
        &session.transport,
        STREAM_CONNECTION_OPEN_TIMEOUT_MS,
    )
    .await
    .map_err(transport_status)
}

fn invalid_update(_: DecodeFeedFrameError) -> Status {
    Status::data_loss("Invalid stream update.")
}
