//! Authenticated WebTransport sessions and feature stream dispatch.

use std::{
    collections::HashMap,
    fmt,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use futures_util::{SinkExt as _, StreamExt as _};
use held_updates::answer_held;
use mimux_models::{
    connections::ConnectionOrigin,
    resource_monitors::traffic::{TrafficClient, TrafficStreamKind},
};
use mimux_wire::{
    feed_fingerprint::FeedFingerprint,
    feed_frames::{FeedCompression, FeedFrameEncoder},
    host_power::StreamConnectionNotice,
    pb,
    streaming::{FRAME_BYTES_MAX, codec::FrameCodec},
};
use prost::Message as _;
use tokio::sync::{Mutex, Semaphore, watch};
use tonic::Status;
use tracing::Instrument as _;
use wtransport::{Endpoint, Identity, ServerConfig, error::ConnectionError};

use crate::{
    connections::{ConnectionAccess, ConnectionRequestOrigin, ConnectionSecurity},
    state::AppState,
    traffic::{ByteCounters, CountedRecvStream, CountedSendStream},
};

mod activity;
mod agents;
mod app_items;
mod catalog_changes;
mod claude_usage;
mod heartbeat;
mod held_updates;
mod modules;
mod phone_card;
mod remote_hosts;
mod terminal;
#[cfg(test)]
mod tests;
mod workspace;

pub(crate) type StreamReader = tokio_util::codec::FramedRead<CountedRecvStream, FrameCodec>;
pub(crate) type StreamWriter = tokio_util::codec::FramedWrite<CountedSendStream, FrameCodec>;

/// One feature stream. Finishing the writer ends it normally; [`reset_stream`] ends it abnormally.
pub(crate) struct StreamSocket {
    pub(crate) reader: StreamReader,
    pub(crate) writer: StreamWriter,
}

/// Application error code carried by streams reset after a protocol violation.
const STREAM_PROTOCOL_VIOLATION: wtransport::VarInt = wtransport::VarInt::from_u32(1);
/// Application error code of a connection closed because this box is going to sleep or shutting
/// down; Chromium does not expose it to the page, so the notice before it tells the app.
const GOING_DOWN_CLOSE_CODE: wtransport::VarInt = wtransport::VarInt::from_u32(2);
/// Bounds the notice that this box is going down, from opening its stream until the client
/// acknowledged it, before the connection closes anyway.
const GOING_DOWN_NOTICE_DURATION_MAX: Duration = Duration::from_millis(500);
/// How long past the deadline for going down a connection keeps a stream to a peer that has not
/// confirmed, so the peer counts as silent, not gone, when the machine is let go.
const PEER_STREAMS_CLOSE_GRACE: Duration = Duration::from_millis(100);

/// Ends a stream after a protocol violation, discarding frames the peer has not received.
pub(crate) fn reset_stream(writer: &mut StreamWriter) {
    let _ = writer
        .get_mut()
        .stream_mut()
        .reset(STREAM_PROTOCOL_VIOLATION);
}

struct Ticket {
    access: ConnectionAccess,
    origin: ConnectionOrigin,
    expires: tokio::time::Instant,
}

impl Ticket {
    /// Admits a session request from `origin` at `now`, or says why it is refused.
    fn admit(
        self,
        now: tokio::time::Instant,
        origin: Option<&str>,
    ) -> Result<Self, SessionRefusal> {
        if self.expires <= now {
            Err(SessionRefusal::TicketExpired)
        } else if self.access.cancellation.is_cancelled() {
            Err(SessionRefusal::AccessEnded)
        } else if origin != Some(self.origin.as_str()) {
            Err(SessionRefusal::OriginMismatch)
        } else {
            Ok(self)
        }
    }
}

/// Why a session request was refused before its connection was accepted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SessionRefusal {
    TicketMissing,
    /// Never issued, already used, or pruned once expired.
    TicketUnknown,
    TicketExpired,
    /// The device's access ended, such as by revocation, after the ticket was issued.
    AccessEnded,
    /// Another page than the one the ticket was issued to.
    OriginMismatch,
}

impl SessionRefusal {
    const fn as_str(self) -> &'static str {
        match self {
            Self::TicketMissing => "no ticket",
            Self::TicketUnknown => "unknown or used ticket",
            Self::TicketExpired => "expired ticket",
            Self::AccessEnded => "access ended",
            Self::OriginMismatch => "origin mismatch",
        }
    }
}

/// Why a WebTransport connection stopped serving streams.
enum ConnectionEnd {
    AccessEnded,
    /// This box is going to sleep or shutting down, as the notice tells the client.
    GoingDown(GoingDown),
    /// The peer closed or lost it, it went idle past its timeout, or the server stopped.
    Closed(ConnectionError),
}

impl fmt::Display for ConnectionEnd {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AccessEnded => formatter.write_str("access ended"),
            Self::GoingDown(_) => formatter.write_str("this box is going down"),
            Self::Closed(error) => error.fmt(formatter),
        }
    }
}

/// What each connection does as this box goes down.
#[derive(Clone)]
struct GoingDown {
    notice: StreamConnectionNotice,
    /// How long a connection may stay open for its streams to peers.
    peer_streams_until: tokio::time::Instant,
    notices: Arc<ClientNotices>,
}

/// How many clients' transport acknowledged the notice that this box goes down, which says nothing
/// of the client reading it, and how many were closed without; a connection that streams to a peer
/// is none.
#[derive(Debug, Default)]
pub(crate) struct ClientNotices {
    acknowledged: AtomicUsize,
    missed: AtomicUsize,
}

impl ClientNotices {
    pub(crate) fn acknowledged(&self) -> usize {
        self.acknowledged.load(Ordering::Relaxed)
    }

    pub(crate) fn missed(&self) -> usize {
        self.missed.load(Ordering::Relaxed)
    }

    fn count(&self, acknowledged: bool) {
        let counter = if acknowledged {
            &self.acknowledged
        } else {
            &self.missed
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }
}

struct Certificates {
    current: Identity,
    next: Identity,
}

pub(crate) struct TransportRuntime {
    endpoint: Endpoint<wtransport::endpoint::endpoint_side::Server>,
    address: SocketAddr,
    certificates: Mutex<Certificates>,
    tickets: Mutex<HashMap<String, Ticket>>,
    /// What each connection does before it closes while this box goes down.
    going_down: watch::Sender<Option<GoingDown>>,
    /// How many accepted connections are open.
    connections_open: watch::Sender<usize>,
}

fn identity() -> anyhow::Result<Identity> {
    Ok(Identity::self_signed(["localhost", "127.0.0.1", "::1"])?)
}

/// Keeps idle connections open; one side's keep-alive is enough for QUIC.
const QUIC_KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(10);
/// Closes a connection and every stream on it after this long without packets from the peer.
///
/// A phone whose screen turns off stops answering keep-alives; a connection that outlives a short
/// screen-off resumes without a new handshake or terminal redraws. QUIC uses the smaller of both
/// peers' values: Chromium advertises 30 seconds, or 300 under its longer-timeout feature, and an
/// iPhone's connections end about 30 seconds after its last packet. Terminal streams of a vanished
/// peer, and their multiplexer clients, end this long after its last packet; a visible page's
/// connection heartbeat replaces a connection that stopped answering sooner, and a hidden page
/// detaches its terminal streams sooner if its scripts still run.
const QUIC_IDLE_TIMEOUT: Duration = Duration::from_secs(300);

const CONNECTIONS_OPEN_MAX: usize = 64;
const STREAMS_PER_CONNECTION_MAX: usize = 64;
const SESSION_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const STREAM_OPEN_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a feed update may wait for the client to take it before its stream ends.
const FEED_SEND_TIMEOUT: Duration = Duration::from_secs(5);

fn configuration(address: SocketAddr, identity: Identity) -> anyhow::Result<ServerConfig> {
    let builder = ServerConfig::builder();
    let builder = match address {
        SocketAddr::V4(_) => builder.with_bind_address(address),
        SocketAddr::V6(address) => {
            builder.with_bind_address_v6(address, wtransport::config::Ipv6DualStackConfig::Allow)
        }
    };
    Ok(builder
        .with_identity(identity)
        .keep_alive_interval(Some(QUIC_KEEP_ALIVE_INTERVAL))
        .max_idle_timeout(Some(QUIC_IDLE_TIMEOUT))?
        .build())
}

impl TransportRuntime {
    pub(crate) fn bind(address: SocketAddr) -> anyhow::Result<Arc<Self>> {
        let current = identity()?;
        let next = identity()?;
        let endpoint = Endpoint::server(configuration(address, current.clone_identity())?)?;
        let address = endpoint.local_addr()?;
        tracing::info!(%address, "WebTransport UDP listener ready");
        Ok(Arc::new(Self {
            endpoint,
            address,
            certificates: Mutex::new(Certificates { current, next }),
            tickets: Mutex::new(HashMap::new()),
            going_down: watch::Sender::new(None),
            connections_open: watch::Sender::new(0),
        }))
    }

    /// Tells every client this box is going down, as `notice` says, and closes its connection,
    /// counting each in the notices returned; clients that connect until [`Self::announce_up`] are
    /// told and closed at once. A connection that streams to a peer stays open until the peer
    /// confirmed what the stream sends last, or shortly past `deadline`.
    pub(crate) fn announce_going_down(
        &self,
        notice: StreamConnectionNotice,
        deadline: tokio::time::Instant,
    ) -> Arc<ClientNotices> {
        let notices = Arc::new(ClientNotices::default());
        self.going_down.send_replace(Some(GoingDown {
            notice,
            peer_streams_until: deadline + PEER_STREAMS_CLOSE_GRACE,
            notices: Arc::clone(&notices),
        }));
        notices
    }

    /// Serves clients again once this box is back up.
    pub(crate) fn announce_up(&self) {
        self.going_down.send_replace(None);
    }

    /// Resolves once no accepted connection is open.
    pub(crate) async fn connections_closed(&self) {
        let mut open = self.connections_open.subscribe();
        let _ = open.wait_for(|open| *open == 0).await;
    }

    pub(crate) async fn bootstrap(
        &self,
        access: ConnectionAccess,
        origin: ConnectionRequestOrigin,
    ) -> Result<pb::OpenStreamConnectionResponse, Status> {
        let mut tickets = self.tickets.lock().await;
        let now = tokio::time::Instant::now();
        tickets
            .retain(|_, ticket| ticket.expires > now && !ticket.access.cancellation.is_cancelled());
        if tickets.len() >= 256 {
            return Err(Status::resource_exhausted(
                "Too many pending stream connections.",
            ));
        }
        let credential = mimux_infra::connections::generate_credential()
            .map_err(|_| Status::internal("Could not create a stream connection."))?;
        let mut url = url::Url::parse(origin.server.as_str())
            .map_err(|_| Status::internal("Invalid stream origin."))?;
        url.set_scheme("https")
            .map_err(|()| Status::internal("Invalid stream origin."))?;
        url.set_port(Some(self.address.port()))
            .map_err(|()| Status::internal("Invalid stream port."))?;
        url.set_path("/streams");
        url.query_pairs_mut()
            .append_pair("ticket", credential.expose());
        tickets.insert(
            credential.expose().to_owned(),
            Ticket {
                access,
                origin: origin.page,
                expires: now + Duration::from_secs(30),
            },
        );
        let certificates = self.certificates.lock().await;
        let certificate_hashes = [&certificates.current, &certificates.next]
            .into_iter()
            .map(|identity| {
                identity.certificate_chain().as_slice()[0]
                    .hash()
                    .as_ref()
                    .to_vec()
            })
            .collect();
        Ok(pb::OpenStreamConnectionResponse {
            url: url.into(),
            certificate_hashes,
            feed_compression: true,
            wire_contract: mimux_wire::WIRE_CONTRACT.to_owned(),
            connection_heartbeat: true,
        })
    }

    pub(crate) async fn run(
        self: Arc<Self>,
        state: AppState,
        security: ConnectionSecurity,
        shutdown: tokio_util::sync::CancellationToken,
    ) {
        let admission = Arc::new(Semaphore::new(CONNECTIONS_OPEN_MAX));
        let mut workers = tokio::task::JoinSet::new();
        let mut rotation = tokio::time::interval(Duration::from_hours(24));
        rotation.tick().await;
        loop {
            tokio::select! {
                () = shutdown.cancelled() => break,
                _ = workers.join_next(), if !workers.is_empty() => {},
                _ = rotation.tick() => {
                    if let Err(error) = self.rotate().await { tracing::error!(%error, "rotating WebTransport certificate"); }
                },
                incoming = self.endpoint.accept() => {
                    let Ok(permit) = admission.clone().try_acquire_owned() else {
                        tracing::warn!(connections_max = CONNECTIONS_OPEN_MAX, "WebTransport connection refused: the server holds its most connections");
                        drop(incoming);
                        continue;
                    };
                    let runtime = self.clone();
                    let state = state.clone();
                    let security = security.clone();
                    workers.spawn(async move {
                        let _permit = permit;
                        let request = match tokio::time::timeout(SESSION_HANDSHAKE_TIMEOUT, incoming).await {
                            Ok(Ok(request)) => request,
                            Ok(Err(error)) => {
                                tracing::info!(%error, "WebTransport handshake failed");
                                return;
                            }
                            Err(_elapsed) => {
                                tracing::info!(timeout_s = SESSION_HANDSHAKE_TIMEOUT.as_secs(), "WebTransport handshake timed out");
                                return;
                            }
                        };
                        runtime.accept(request, state, security).await;
                    });
                }
            }
        }
        self.endpoint
            .close(wtransport::VarInt::from_u32(0), b"server stopping");
        drain_workers(&mut workers).await;
    }

    async fn rotate(&self) -> anyhow::Result<()> {
        let next = identity()?;
        let mut certificates = self.certificates.lock().await;
        self.endpoint.reload_config(
            configuration(self.address, certificates.next.clone_identity())?,
            false,
        )?;
        certificates.current = std::mem::replace(&mut certificates.next, next);
        Ok(())
    }

    /// Takes the ticket `request` names and admits the session it asks for, or says why not.
    async fn admit(
        &self,
        request: &wtransport::endpoint::SessionRequest,
    ) -> Result<Ticket, SessionRefusal> {
        let url = url::Url::parse(&format!("https://localhost{}", request.path()));
        let ticket_key = url
            .ok()
            .filter(|url| url.path() == "/streams")
            .and_then(|url| {
                url.query_pairs()
                    .find(|(key, _)| key == "ticket")
                    .map(|(_, value)| value.into_owned())
            });
        match ticket_key {
            Some(key) => self
                .tickets
                .lock()
                .await
                .remove(&key)
                .ok_or(SessionRefusal::TicketUnknown),
            None => Err(SessionRefusal::TicketMissing),
        }
        .and_then(|ticket| ticket.admit(tokio::time::Instant::now(), request.origin()))
    }

    async fn accept(
        &self,
        request: wtransport::endpoint::SessionRequest,
        state: AppState,
        security: ConnectionSecurity,
    ) {
        let ticket = match self.admit(&request).await {
            Ok(ticket) => ticket,
            Err(refusal) => {
                tracing::info!(
                    reason = refusal.as_str(),
                    remote_address = %request.remote_address(),
                    origin = request.origin(),
                    "WebTransport session refused"
                );
                request.forbidden().await;
                return;
            }
        };
        let connection = match request.accept().await {
            Ok(connection) => connection,
            Err(error) => {
                tracing::info!(%error, "accepting a WebTransport session failed");
                return;
            }
        };
        let open = OpenCount::count(&self.connections_open);
        let peer_streams = Arc::new(watch::Sender::new(0_usize));
        let mut going_down = self.going_down.subscribe();
        let (client, _tracked) = state.traffic.track_connection(
            TrafficClient::identify(
                ticket.access.device.clone(),
                Some(connection.remote_address().ip()),
            ),
            connection.quic_connection().clone(),
        );
        let connection_span = tracing::info_span!(
            "webtransport_connection",
            connection = connection.stable_id(),
            client = %client
        );
        tracing::info!(
            parent: &connection_span,
            remote_address = %connection.remote_address(),
            "WebTransport connection opened"
        );
        let opened_at = tokio::time::Instant::now();
        let mut streams_opened: u64 = 0;
        let mut streams = tokio::task::JoinSet::new();
        let end = loop {
            if let Some(going_down) = going_down.borrow_and_update().clone() {
                break ConnectionEnd::GoingDown(going_down);
            }
            tokio::select! {
                () = ticket.access.cancellation.cancelled() => break ConnectionEnd::AccessEnded,
                Ok(()) = going_down.changed() => {},
                _ = streams.join_next(), if !streams.is_empty() => {},
                incoming = connection.accept_bi() => {
                    let (send, receive) = match incoming {
                        Ok(stream) => stream,
                        Err(error) => break ConnectionEnd::Closed(error),
                    };
                    if streams.len() >= STREAMS_PER_CONNECTION_MAX {
                        tracing::warn!(parent: &connection_span, streams_max = STREAMS_PER_CONNECTION_MAX, "WebTransport stream refused: its connection holds its most streams");
                        drop((send, receive));
                        continue;
                    }
                    streams_opened += 1;
                    let counters = Arc::new(ByteCounters::default());
                    let socket = StreamSocket {
                        reader: StreamReader::new(CountedRecvStream::new(receive, Arc::clone(&counters)), FrameCodec::new(FRAME_BYTES_MAX)),
                        writer: StreamWriter::new(CountedSendStream::new(send, Arc::clone(&counters)), FrameCodec::new(FRAME_BYTES_MAX)),
                    };
                    let state = state.clone();
                    let security = security.clone();
                    let access = ticket.access.clone();
                    let traffic = StreamTraffic { client: client.clone(), counters };
                    let stream_span = tracing::info_span!(parent: &connection_span, "webtransport_stream", kind = tracing::field::Empty);
                    let peer_streams = Arc::clone(&peer_streams);
                    streams.spawn(dispatch(socket, state, security, access, traffic, peer_streams).instrument(stream_span));
                }
            }
        };
        tracing::info!(
            parent: &connection_span,
            reason = %end,
            lifetime_s = opened_at.elapsed().as_secs(),
            streams_opened,
            rtt_ms = u64::try_from(connection.rtt().as_millis()).unwrap_or(u64::MAX),
            "WebTransport connection ended"
        );
        close_connection(&connection, &end, &peer_streams).await;
        drop(open);
        drain_workers(&mut streams).await;
    }
}

/// Closes `connection` as `end` asks: after a notice, and once its `peer_streams` ended, when this
/// box goes down.
async fn close_connection(
    connection: &wtransport::Connection,
    end: &ConnectionEnd,
    peer_streams: &watch::Sender<usize>,
) {
    match end {
        ConnectionEnd::GoingDown(going_down) => {
            let mut peer_streams = peer_streams.subscribe();
            let to_client = *peer_streams.borrow() == 0;
            let notify = async {
                let acknowledged = send_going_down_notice(connection, going_down.notice).await;
                if to_client {
                    going_down.notices.count(acknowledged);
                }
            };
            let peers_settled = async {
                let _ = tokio::time::timeout_at(
                    going_down.peer_streams_until,
                    peer_streams.wait_for(|open| *open == 0),
                )
                .await;
            };
            tokio::join!(notify, peers_settled);
            connection.close(GOING_DOWN_CLOSE_CODE, b"this box is going down");
        }
        ConnectionEnd::AccessEnded | ConnectionEnd::Closed(_) => {
            connection.close(wtransport::VarInt::from_u32(0), b"connection closed");
        }
    }
}

/// Counts an accepted connection, or a stream to a peer on one, as open until it drops.
struct OpenCount<'open>(&'open watch::Sender<usize>);

impl<'open> OpenCount<'open> {
    fn count(open: &'open watch::Sender<usize>) -> Self {
        open.send_modify(|open| *open += 1);
        Self(open)
    }
}

impl Drop for OpenCount<'_> {
    fn drop(&mut self) {
        self.0.send_modify(|open| *open = open.saturating_sub(1));
    }
}

/// Sends `notice` on a stream of its own and waits for the client to acknowledge it, within
/// [`GOING_DOWN_NOTICE_DURATION_MAX`], returning whether it did; Chromium reports a connection's
/// close code as a lost connection, so the notice is what tells the app why.
async fn send_going_down_notice(
    connection: &wtransport::Connection,
    notice: StreamConnectionNotice,
) -> bool {
    let sent = tokio::time::timeout(GOING_DOWN_NOTICE_DURATION_MAX, async {
        let mut stream = connection.open_uni().await?.await?;
        stream
            .write_all(&mimux_wire::host_power::encode_stream_connection_notice(
                notice,
            ))
            .await?;
        stream.finish().await?;
        let _ = stream.stopped().await;
        anyhow::Ok(())
    })
    .await;
    match &sent {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::debug!(
            error = format!("{error:#}"),
            "telling a client this box goes down failed"
        ),
        Err(_) => tracing::debug!("a client did not acknowledge that this box goes down in time"),
    }
    matches!(sent, Ok(Ok(())))
}

/// The client a stream belongs to and what it exchanged, counted under the kind it opens as.
struct StreamTraffic {
    client: TrafficClient,
    counters: Arc<ByteCounters>,
}

async fn dispatch(
    mut socket: StreamSocket,
    state: AppState,
    security: ConnectionSecurity,
    access: ConnectionAccess,
    traffic: StreamTraffic,
    peer_streams: Arc<watch::Sender<usize>>,
) {
    let (request, compression) = read_stream_open(&mut socket).await;
    let feed = FeedFrameEncoder::new(compression);
    let kind = stream_kind(request.as_ref());
    tracing::Span::current().record("kind", kind.as_str());
    let _tracked = state
        .traffic
        .track_stream(traffic.client, kind, traffic.counters);
    match request {
        Some(pb::stream_open::Request::Terminal(hello)) => {
            if let Err(error) =
                terminal::handle_terminal_socket(socket, state, hello, access.cancellation).await
            {
                tracing::warn!(%error, "terminal stream ended");
            }
        }
        Some(pb::stream_open::Request::Activity(true)) => {
            activity::handler(socket, state, access).await;
        }
        Some(pb::stream_open::Request::ProfileTabs(request)) => {
            let held = held_fingerprint(request.held_fingerprint);
            let updates = crate::grpc::profile_terminal_tabs::watch(&state, request).await;
            let updates = updates.map(|updates| answer_held(updates, held));
            forward_updates(socket, feed, updates).await;
        }
        Some(pb::stream_open::Request::SystemSettings(request)) => {
            let held = held_fingerprint(request.held_fingerprint);
            let updates = crate::grpc::system_settings::watch(&state).await;
            forward_updates(
                socket,
                feed,
                updates.map(|updates| answer_held(updates, held)),
            )
            .await;
        }
        Some(pb::stream_open::Request::CatalogChanges(request)) => {
            forward_updates(socket, feed, Ok(catalog_changes::watch(&state, &request))).await;
        }
        Some(pb::stream_open::Request::RemoteHosts(request)) => {
            let held = held_fingerprint(request.held_fingerprint);
            forward_updates(
                socket,
                feed,
                Ok(answer_held(remote_hosts::watch(&state), held)),
            )
            .await;
        }
        Some(pb::stream_open::Request::Agents(request)) => {
            let held =
                held_fingerprint(request.held_summary_fingerprint.filter(|_| request.summary));
            forward_updates(
                socket,
                feed,
                Ok(answer_held(agents::watch(&state, request), held)),
            )
            .await;
        }
        Some(pb::stream_open::Request::AppItems(request)) => {
            let held =
                held_fingerprint(request.held_summary_fingerprint.filter(|_| request.summary));
            forward_updates(
                socket,
                feed,
                Ok(answer_held(app_items::watch(&state, request), held)),
            )
            .await;
        }
        Some(pb::stream_open::Request::Usage(_)) => {
            forward_updates(socket, feed, Ok(claude_usage::watch(&state))).await;
        }
        Some(pb::stream_open::Request::PhoneCard(_)) => {
            forward_updates(socket, feed, Ok(phone_card::watch(&state.phone_card))).await;
        }
        Some(pb::stream_open::Request::Workspace(request)) => {
            let _open = OpenCount::count(&peer_streams);
            workspace::serve(socket, feed, &state, &access, request).await;
        }
        Some(pb::stream_open::Request::GitBranches(_)) => {
            forward_updates(socket, feed, modules::git_branches(&state)).await;
        }
        Some(pb::stream_open::Request::TaskChanges(request)) => {
            forward_updates(socket, feed, modules::task_changes(&state, request).await).await;
        }
        Some(pb::stream_open::Request::Pairing(request)) => {
            forward_updates(
                socket,
                feed,
                crate::grpc::connections::pairing_watch::watch(&security, request),
            )
            .await;
        }
        Some(pb::stream_open::Request::ConnectionHeartbeat(_)) => heartbeat::echo(socket).await,
        _ => {}
    }
}

/// The request a stream's first frame opens and the feed compression it asks for; a frame that
/// is not a `StreamOpen` resets the stream.
async fn read_stream_open(
    socket: &mut StreamSocket,
) -> (Option<pb::stream_open::Request>, FeedCompression) {
    let frame = match tokio::time::timeout(STREAM_OPEN_TIMEOUT, socket.reader.next()).await {
        Ok(Some(Ok(frame))) => frame,
        Ok(Some(Err(error))) => {
            tracing::info!(%error, "reading a WebTransport stream's opening request failed");
            return (None, FeedCompression::Off);
        }
        Ok(None) => {
            tracing::info!("WebTransport stream ended before its opening request");
            return (None, FeedCompression::Off);
        }
        Err(_elapsed) => {
            tracing::info!(
                timeout_s = STREAM_OPEN_TIMEOUT.as_secs(),
                "WebTransport stream sent no opening request in time"
            );
            return (None, FeedCompression::Off);
        }
    };
    match pb::StreamOpen::decode(frame) {
        Ok(open) => {
            let compression = FeedCompression::requested(&open);
            (open.request, compression)
        }
        Err(error) => {
            tracing::warn!(%error, "WebTransport stream sent an unreadable opening request");
            reset_stream(&mut socket.writer);
            (None, FeedCompression::Off)
        }
    }
}

fn held_fingerprint(wire: Option<u64>) -> Option<FeedFingerprint> {
    wire.map(FeedFingerprint::from_wire)
}

fn stream_kind(request: Option<&pb::stream_open::Request>) -> TrafficStreamKind {
    use pb::stream_open::Request;

    match request {
        Some(Request::Terminal(_)) => TrafficStreamKind::Terminal,
        Some(Request::Activity(_)) => TrafficStreamKind::Activity,
        Some(Request::ProfileTabs(_)) => TrafficStreamKind::ProfileTabs,
        Some(Request::SystemSettings(_)) => TrafficStreamKind::SystemSettings,
        Some(Request::CatalogChanges(_)) => TrafficStreamKind::CatalogChanges,
        Some(Request::RemoteHosts(_)) => TrafficStreamKind::RemoteHosts,
        Some(Request::Agents(_)) => TrafficStreamKind::Agents,
        Some(Request::AppItems(_)) => TrafficStreamKind::AppItems,
        Some(Request::Usage(_)) => TrafficStreamKind::Usage,
        Some(Request::PhoneCard(_)) => TrafficStreamKind::PhoneCard,
        Some(Request::Workspace(_)) => TrafficStreamKind::Workspace,
        Some(Request::GitBranches(_)) => TrafficStreamKind::GitBranches,
        Some(Request::TaskChanges(_)) => TrafficStreamKind::TaskChanges,
        Some(Request::Pairing(_)) => TrafficStreamKind::Pairing,
        Some(Request::ConnectionHeartbeat(_)) => TrafficStreamKind::ConnectionHeartbeat,
        None => TrafficStreamKind::Unopened,
    }
}

type Updates<T> = std::pin::Pin<Box<dyn futures_util::Stream<Item = Result<T, Status>> + Send>>;

async fn forward_updates<T: prost::Message>(
    mut socket: StreamSocket,
    mut feed: FeedFrameEncoder,
    updates: Result<Updates<T>, Status>,
) {
    let result = match updates {
        Err(error) => Err(error),
        Ok(mut updates) => loop {
            tokio::select! {
                _ = socket.reader.next() => return,
                update = updates.next() => match update {
                    Some(Ok(update)) => match send_update(&mut socket.writer, &mut feed, &update).await {
                        Ok(true) => {}
                        Ok(false) => return,
                        Err(error) => break Err(error),
                    },
                    Some(Err(error)) => break Err(error),
                    None => break Ok(()),
                }
            }
        },
    };
    end_updates(socket, result).await;
}

/// Sends `update`, returning whether the client took it; fails when it could not be encoded.
async fn send_update<T: prost::Message>(
    writer: &mut StreamWriter,
    feed: &mut FeedFrameEncoder,
    update: &T,
) -> Result<bool, Status> {
    let frame = feed
        .encode(update)
        .map_err(|error| Status::internal(error.to_string()))?;
    match tokio::time::timeout(FEED_SEND_TIMEOUT, writer.send(frame)).await {
        Ok(Ok(())) => Ok(true),
        Ok(Err(error)) => {
            tracing::info!(%error, "sending a feed update failed");
            Ok(false)
        }
        Err(_elapsed) => {
            tracing::info!(
                timeout_s = FEED_SEND_TIMEOUT.as_secs(),
                "feed stream ended: the client took no update in time"
            );
            Ok(false)
        }
    }
}

/// Ends a feed stream normally, or abnormally once its updates failed.
async fn end_updates(mut socket: StreamSocket, result: Result<(), Status>) {
    match result {
        Ok(()) => {
            let _ = tokio::time::timeout(Duration::from_secs(5), socket.writer.close()).await;
        }
        Err(error) => {
            tracing::warn!(code = ?error.code(), message = error.message(), "stream updates failed");
            reset_stream(&mut socket.writer);
        }
    }
}

async fn drain_workers(workers: &mut tokio::task::JoinSet<()>) {
    if tokio::time::timeout(Duration::from_secs(8), async {
        while workers.join_next().await.is_some() {}
    })
    .await
    .is_err()
    {
        workers.abort_all();
        while workers.join_next().await.is_some() {}
    }
}
