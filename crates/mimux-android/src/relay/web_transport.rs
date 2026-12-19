//! The relay's WebTransport listener: UDP at the HTTP listener's address and port, serving the
//! certificate [the schedule](super::certificates) picks, admitting sessions at
//! [`PHONE_RELAY_SESSION_PATH`] from the app's pages, and answering the protocol
//! [`mimux_models::phone_relay`] describes on each stream a page opens.

use std::{
    collections::HashMap,
    net::{SocketAddr, SocketAddrV4},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use bytes::{Bytes, BytesMut};
use mimux_models::{
    connections::{ConnectionOrigin, HttpsConnectionOrigin},
    phone_computer_list::PhoneComputerName,
    phone_relay::{
        PHONE_RELAY_PROTOCOL, PHONE_RELAY_SESSION_PATH, PhoneRelayCertificates,
        PhoneRelayClientFrame, PhoneRelayServerFrame, PhoneWakeOutcome,
    },
};
use mimux_wire::{
    phone_relay::{
        PHONE_RELAY_FRAME_BYTES_MAX, phone_relay_client_frame_from_json,
        phone_relay_server_frame_to_json,
    },
    streaming::{decode_frame, encode_frame},
};
use tokio::{sync::Semaphore, task::JoinSet};
use wtransport::{
    Identity, RecvStream, SendStream, ServerConfig, VarInt,
    endpoint::{IncomingSessionFuture, SessionRequest},
    quinn,
};

use super::{
    PageOriginRule, WallClock, access, certificate_store::RelayCertificates, sessions::SessionBook,
    snapshot, wake_limit::WakeRequestLimit,
};
use crate::{boot_clock::BootInstant, watch::ComputerWatch};

/// How long a page's QUIC and WebTransport handshake may take.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// How many handshakes the relay runs at once; it ignores more as they arrive.
const HANDSHAKES_MAX: usize = 8;
/// How often the relay sends a packet on a quiet connection.
const KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(10);
/// How long a connection lasts without a packet from its page.
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// How many streams a session keeps open at once: one watch and a few wakes.
const STREAMS_PER_SESSION_MAX: usize = 4;
/// How long a page may take to send a stream's first frame.
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(10);
/// The code of a stream reset after a frame the protocol does not allow there.
const STREAM_PROTOCOL_VIOLATION: VarInt = VarInt::from_u32(1);
/// The code of a session the relay closes: quiet too long, too old, or giving way to a new one.
const SESSION_ENDED: u32 = 0;

/// What the HTTP and WebTransport listeners share across the relay's binds.
#[derive(Clone)]
pub(super) struct RelayShared {
    pub(super) watch: ComputerWatch,
    pub(super) wake_limit: Arc<Mutex<WakeRequestLimit>>,
    pub(super) page_origins: PageOriginRule,
    pub(super) wall_clock: WallClock,
}

/// The relay's certificates, which outlive each bind.
pub(super) type SharedCertificates = Arc<Mutex<RelayCertificates>>;

/// The listener at one address.
pub(super) struct WebTransportListener {
    endpoint: quinn::Endpoint,
    handshake_config: Arc<quinn::ServerConfig>,
    context: ListenerContext,
    handshakes: Arc<Semaphore>,
}

#[derive(Clone)]
struct ListenerContext {
    shared: RelayShared,
    certificates: SharedCertificates,
    sessions: Arc<Mutex<Sessions>>,
    listen: SocketAddrV4,
}

/// The open sessions and how to close each, keyed by connection.
struct Sessions {
    book: SessionBook<usize>,
    connections: HashMap<usize, wtransport::quinn::Connection>,
}

#[derive(Debug, thiserror::Error)]
pub(super) enum BindWebTransportError {
    #[error("the relay holds no certificate to serve")]
    NoCertificate,
    #[error(transparent)]
    IdleTimeout(#[from] wtransport::config::InvalidIdleTimeout),
    #[error(transparent)]
    Bind(#[from] std::io::Error),
}

/// Why a session request was turned away.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SessionRefusal {
    Host,
    Path,
    Origin,
}

/// How a stream ended early.
#[derive(Debug, thiserror::Error)]
enum StreamEnd {
    #[error("the page sent a frame the protocol does not allow there")]
    Violation,
    #[error("the stream closed: {0}")]
    Closed(String),
    #[error("the page sent no frame in time")]
    Silent,
}

impl WebTransportListener {
    /// Listens at `listen` over UDP with the certificate to serve now.
    pub(super) fn bind(
        listen: SocketAddrV4,
        shared: RelayShared,
        certificates: SharedCertificates,
    ) -> Result<Self, BindWebTransportError> {
        let identity = lock(&certificates)
            .serving()
            .ok_or(BindWebTransportError::NoCertificate)?;
        let config = configuration(listen, identity)?;
        let endpoint = quinn::Endpoint::new(
            config.quic_endpoint_config().clone(),
            Some(config.quic_config().clone()),
            std::net::UdpSocket::bind(listen)?,
            Arc::new(quinn::TokioRuntime),
        )?;
        Ok(Self {
            endpoint,
            handshake_config: Arc::new(config.quic_config().clone()),
            context: ListenerContext {
                shared,
                certificates,
                sessions: Arc::new(Mutex::new(Sessions {
                    book: SessionBook::new(),
                    connections: HashMap::new(),
                })),
                listen,
            },
            handshakes: Arc::new(Semaphore::new(HANDSHAKES_MAX)),
        })
    }

    /// The next page that starts a handshake.
    pub(super) async fn next(&self) -> Option<quinn::Incoming> {
        self.endpoint.accept().await
    }

    /// Brings the certificates up to now and serves another once the week changed.
    pub(super) fn refresh_certificates(&mut self) {
        let serving = {
            let mut certificates = lock(&self.context.certificates);
            if !certificates.refresh(self.context.shared.wall_clock.now()) {
                return;
            }
            certificates.serving()
        };
        let Some(identity) = serving else {
            return;
        };
        match configuration(self.context.listen, identity) {
            Ok(config) => {
                self.endpoint
                    .set_server_config(Some(config.quic_config().clone()));
                self.handshake_config = Arc::new(config.quic_config().clone());
                log::info!("the wake relay serves another certificate");
            }
            Err(error) => log::warn!("the wake relay cannot serve its new certificate: {error}"),
        }
    }

    /// Closes the sessions past their bounds.
    pub(super) fn sweep(&self) {
        self.context.sweep();
    }

    /// Runs the handshake of `incoming` and serves its session if the relay admits it.
    pub(super) fn take(&mut self, incoming: quinn::Incoming) {
        self.refresh_certificates();
        self.context.sweep();
        let Ok(permit) = Arc::clone(&self.handshakes).try_acquire_owned() else {
            log::debug!("the wake relay runs {HANDSHAKES_MAX} handshakes; ignoring another");
            return;
        };
        // Quinn snapshots the configuration at packet arrival, before this handshake
        // can trigger the weekly certificate change.
        let connecting = match incoming.accept_with(Arc::clone(&self.handshake_config)) {
            Ok(connecting) => connecting,
            Err(error) => {
                log::debug!("the wake relay could not start a handshake: {error}");
                return;
            }
        };
        let incoming = IncomingSessionFuture::with_quic_connecting(connecting);
        let context = self.context.clone();
        tokio::spawn(async move {
            let request = match tokio::time::timeout(HANDSHAKE_TIMEOUT, incoming).await {
                Ok(Ok(request)) => request,
                Ok(Err(error)) => {
                    log::debug!("a wake relay handshake failed: {error}");
                    return;
                }
                Err(_) => {
                    log::debug!("a wake relay handshake timed out");
                    return;
                }
            };
            drop(permit);
            context.admit(request).await;
        });
    }

    /// Closes every session and the socket.
    pub(super) fn close(self) {
        self.endpoint.close(
            quinn::VarInt::from_u32(SESSION_ENDED),
            b"the relay stops listening here",
        );
    }
}

impl ListenerContext {
    fn admitted_pages(&self) -> Vec<ConnectionOrigin> {
        match &self.shared.page_origins {
            PageOriginRule::Only(origins) => origins.clone(),
            PageOriginRule::ComputerList => self
                .shared
                .watch
                .page_origins()
                .unwrap_or_default()
                .into_iter()
                .map(HttpsConnectionOrigin::into_origin)
                .collect(),
        }
    }

    fn check(&self, request: &SessionRequest) -> Result<(), SessionRefusal> {
        access::check_host(Some(request.authority()), self.listen)
            .map_err(|_| SessionRefusal::Host)?;
        let path = request.path();
        let path = path.split_once('?').map_or(path, |(path, _)| path);
        if path != PHONE_RELAY_SESSION_PATH {
            return Err(SessionRefusal::Path);
        }
        access::check_page_origin(request.origin(), &self.admitted_pages())
            .map_err(|_| SessionRefusal::Origin)
    }

    async fn admit(self, request: SessionRequest) {
        if let Err(refusal) = self.check(&request) {
            log::info!(
                "the wake relay refused a session from {} at {} for {:?}: {refusal:?}",
                request.remote_address(),
                request.authority(),
                request.origin()
            );
            match refusal {
                SessionRefusal::Path => request.not_found().await,
                SessionRefusal::Host | SessionRefusal::Origin => request.forbidden().await,
            }
            return;
        }
        let connection = match request.accept().await {
            Ok(connection) => connection,
            Err(error) => {
                log::debug!("a wake relay session ended as it opened: {error}");
                return;
            }
        };
        let key = connection.stable_id();
        log::info!(
            "the wake relay opened a session for {}",
            connection.remote_address()
        );
        {
            let mut sessions = self.sessions();
            let ended = sessions.book.admit(key, self.shared.wall_clock.now());
            sessions
                .connections
                .insert(key, connection.quic_connection().clone());
            sessions.close(&ended);
        }
        self.serve(connection, key).await;
        self.sessions().forget(key);
    }

    async fn serve(&self, connection: wtransport::Connection, key: usize) {
        let mut streams = JoinSet::new();
        loop {
            tokio::select! {
                accepted = connection.accept_bi() => {
                    let Ok((send, receive)) = accepted else {
                        return;
                    };
                    self.sweep();
                    if streams.len() >= STREAMS_PER_SESSION_MAX {
                        log::debug!("a wake relay session holds {STREAMS_PER_SESSION_MAX} streams; refusing another");
                        continue;
                    }
                    let context = self.clone();
                    streams.spawn(async move {
                        let mut stream = FrameStream::new(send, receive);
                        if let Err(end) = context.answer(&mut stream, key).await {
                            log::debug!("a wake relay stream ended: {end}");
                            if matches!(end, StreamEnd::Violation) {
                                stream.reset();
                            }
                        }
                    });
                }
                Some(_) = streams.join_next(), if !streams.is_empty() => {}
            }
        }
    }

    /// Answers one stream: a watch, which a hello opens, or one wake.
    async fn answer(&self, stream: &mut FrameStream, key: usize) -> Result<(), StreamEnd> {
        let first = tokio::time::timeout(FIRST_FRAME_TIMEOUT, stream.read())
            .await
            .map_err(|_| StreamEnd::Silent)??
            .ok_or(StreamEnd::Violation)?;
        self.heard(key);
        match phone_relay_client_frame_from_json(&first).map_err(|_| StreamEnd::Violation)? {
            PhoneRelayClientFrame::Hello {
                protocol: PHONE_RELAY_PROTOCOL,
            } => self.watch(stream, key).await,
            PhoneRelayClientFrame::Hello { .. } => {
                stream
                    .write(&PhoneRelayServerFrame::Unsupported {
                        protocol: PHONE_RELAY_PROTOCOL,
                    })
                    .await?;
                stream.finish().await
            }
            PhoneRelayClientFrame::Wake { computer } => {
                let outcome = self.wake(&computer);
                stream
                    .write(&PhoneRelayServerFrame::WakeOutcome(outcome))
                    .await?;
                stream.finish().await
            }
            PhoneRelayClientFrame::Read => Err(StreamEnd::Violation),
        }
    }

    /// Answers the hello with the certificates and the state, and each read with the state, after
    /// the certificates whenever they changed.
    async fn watch(&self, stream: &mut FrameStream, key: usize) -> Result<(), StreamEnd> {
        let mut listed = self.write_certificates(stream).await?;
        self.write_state(stream).await?;
        loop {
            let Some(frame) = stream.read().await? else {
                return stream.finish().await;
            };
            self.heard(key);
            match phone_relay_client_frame_from_json(&frame) {
                Ok(PhoneRelayClientFrame::Read) => {}
                _ => return Err(StreamEnd::Violation),
            }
            if lock(&self.certificates).revision() != listed {
                listed = self.write_certificates(stream).await?;
            }
            self.write_state(stream).await?;
        }
    }

    /// Writes the certificates and gives back the revision it wrote.
    async fn write_certificates(&self, stream: &mut FrameStream) -> Result<u64, StreamEnd> {
        let (revision, certificates) = {
            let certificates = lock(&self.certificates);
            (
                certificates.revision(),
                certificates.published(self.shared.wall_clock.now()),
            )
        };
        stream
            .write(&PhoneRelayServerFrame::Certificates(
                PhoneRelayCertificates {
                    listen: self.listen,
                    certificates,
                },
            ))
            .await?;
        Ok(revision)
    }

    async fn write_state(&self, stream: &mut FrameStream) -> Result<(), StreamEnd> {
        let home = self.shared.watch.read(BootInstant::now());
        let state = snapshot::relay_state(&home).map_err(|repeated| {
            log::warn!("the wake relay cannot show its computers: {repeated}");
            StreamEnd::Closed("the computers repeat a name".to_owned())
        })?;
        stream.write(&PhoneRelayServerFrame::State(state)).await
    }

    fn wake(&self, computer: &PhoneComputerName) -> PhoneWakeOutcome {
        let taken = self
            .shared
            .wake_limit
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take(BootInstant::now());
        if let Err(wait) = taken {
            return PhoneWakeOutcome::TooMany {
                retry_after: wait.max(Duration::from_secs(1)),
            };
        }
        snapshot::wake_outcome(self.shared.watch.request_wake(computer, BootInstant::now()))
    }

    fn heard(&self, key: usize) {
        let mut sessions = self.sessions();
        let ended = sessions.book.heard(key, self.shared.wall_clock.now());
        sessions.close(&ended);
    }

    fn sweep(&self) {
        let mut sessions = self.sessions();
        let ended = sessions.book.sweep(self.shared.wall_clock.now());
        sessions.close(&ended);
    }

    fn sessions(&self) -> MutexGuard<'_, Sessions> {
        lock(&self.sessions)
    }
}

impl Sessions {
    fn close(&mut self, keys: &[usize]) {
        for key in keys {
            if let Some(connection) = self.connections.remove(key) {
                log::info!(
                    "the wake relay closes the session of {}",
                    connection.remote_address()
                );
                connection.close(
                    wtransport::quinn::VarInt::from_u32(SESSION_ENDED),
                    b"session ended",
                );
            }
        }
    }

    fn forget(&mut self, key: usize) {
        self.book.remove(key);
        self.connections.remove(&key);
    }
}

/// A stream's frames, each a length-prefixed JSON message.
struct FrameStream {
    send: SendStream,
    receive: RecvStream,
    received: BytesMut,
}

impl FrameStream {
    fn new(send: SendStream, receive: RecvStream) -> Self {
        Self {
            send,
            receive,
            received: BytesMut::new(),
        }
    }

    /// The next frame, or `None` once the page finished the stream between frames.
    async fn read(&mut self) -> Result<Option<Bytes>, StreamEnd> {
        let mut chunk = [0_u8; 4096];
        loop {
            if let Some(frame) = decode_frame(&mut self.received, PHONE_RELAY_FRAME_BYTES_MAX)
                .map_err(|_| StreamEnd::Violation)?
            {
                return Ok(Some(frame));
            }
            match self.receive.read(&mut chunk).await {
                Ok(Some(read)) => self.received.extend_from_slice(&chunk[..read]),
                Ok(None) if self.received.is_empty() => return Ok(None),
                Ok(None) => return Err(StreamEnd::Violation),
                Err(error) => return Err(StreamEnd::Closed(error.to_string())),
            }
        }
    }

    async fn write(&mut self, frame: &PhoneRelayServerFrame) -> Result<(), StreamEnd> {
        let json = phone_relay_server_frame_to_json(frame)
            .map_err(|error| StreamEnd::Closed(error.to_string()))?;
        let mut framed = BytesMut::new();
        encode_frame(&json, &mut framed, PHONE_RELAY_FRAME_BYTES_MAX)
            .map_err(|error| StreamEnd::Closed(error.to_string()))?;
        self.send
            .write_all(&framed)
            .await
            .map_err(|error| StreamEnd::Closed(error.to_string()))
    }

    async fn finish(&mut self) -> Result<(), StreamEnd> {
        self.send
            .finish()
            .await
            .map_err(|error| StreamEnd::Closed(error.to_string()))
    }

    fn reset(&mut self) {
        // A stream the page already closed has nothing left to reset.
        let _ = self.send.reset(STREAM_PROTOCOL_VIOLATION);
    }
}

fn configuration(
    listen: SocketAddrV4,
    identity: Identity,
) -> Result<ServerConfig, wtransport::config::InvalidIdleTimeout> {
    Ok(ServerConfig::builder()
        .with_bind_address(SocketAddr::V4(listen))
        .with_identity(identity)
        .keep_alive_interval(Some(KEEP_ALIVE_INTERVAL))
        .max_idle_timeout(Some(IDLE_TIMEOUT))?
        .build())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Each change to the guarded values is one call, so they stay whole across a panic.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
