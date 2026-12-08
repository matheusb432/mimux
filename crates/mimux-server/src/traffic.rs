//! The server's running traffic tally, which resource monitors read: each client's WebTransport
//! stream frames by the kind each stream opened as, its HTTP request and response bodies by
//! route, and its QUIC connections' own counts. What a connection, stream, or call exchanged
//! stays in the totals once it ends.
//!
//! Live entries are bounded by the listeners' admission limits; the totals by
//! [`TrafficUsage`]'s own bounds.

use std::{
    collections::HashMap,
    io,
    net::{IpAddr, SocketAddr},
    pin::Pin,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    task::{Context, Poll},
};

use axum::{
    body::Body,
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, header},
    middleware::Next,
    response::Response,
};
use bytes::Bytes;
use hyper::body::{Frame, SizeHint};
use mimux_application::ports::TrafficReader;
use mimux_models::{
    connections::AuthenticatedDevice,
    resource_monitors::traffic::{
        CallTraffic, GrpcMethod, QuicTraffic, TrafficBytes, TrafficClient, TrafficRoute,
        TrafficStreamKind, TrafficUsage,
    },
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use wtransport::quinn;

use crate::connections::{ConnectionAccess, app_grants::AuthorizedAppGrant};

#[derive(Clone, Default)]
pub(crate) struct TrafficAccounting(Arc<Mutex<Ledger>>);

#[derive(Default)]
struct Ledger {
    closed: TrafficUsage,
    live: HashMap<u64, Live>,
    live_id_next: u64,
}

enum Live {
    Stream {
        client: TrafficClient,
        kind: TrafficStreamKind,
        counters: Arc<ByteCounters>,
    },
    Call {
        client: TrafficClient,
        route: TrafficRoute,
        counters: Arc<ByteCounters>,
    },
    Connection {
        client: TrafficClient,
        connection: quinn::Connection,
    },
}

impl Live {
    /// Adds what it exchanged so far; `open` counts a connection as an open session.
    fn add_to(&self, usage: &mut TrafficUsage, open: bool) {
        match self {
            Self::Stream {
                client,
                kind,
                counters,
            } => usage.add_stream(client, *kind, counters.bytes()),
            Self::Call {
                client,
                route,
                counters,
            } => usage.add_call(
                client,
                route.clone(),
                CallTraffic {
                    calls: 0,
                    bytes: counters.bytes(),
                },
            ),
            Self::Connection { client, connection } => {
                usage.add_quic(client, quic_traffic(&connection.stats()));
                if open {
                    usage.add_sessions_open(client, 1);
                }
            }
        }
    }
}

/// What one stream or call sent to its client and received from it.
#[derive(Default)]
pub(crate) struct ByteCounters {
    sent: AtomicU64,
    received: AtomicU64,
}

impl ByteCounters {
    fn add_sent(&self, bytes: usize) {
        self.sent
            .fetch_add(u64::try_from(bytes).unwrap_or(u64::MAX), Ordering::Relaxed);
    }

    fn add_received(&self, bytes: usize) {
        self.received
            .fetch_add(u64::try_from(bytes).unwrap_or(u64::MAX), Ordering::Relaxed);
    }

    fn bytes(&self) -> TrafficBytes {
        TrafficBytes {
            sent: self.sent.load(Ordering::Relaxed),
            received: self.received.load(Ordering::Relaxed),
        }
    }
}

/// Moves its live entry into the totals once dropped.
pub(crate) struct TrafficTracked {
    ledger: Arc<Mutex<Ledger>>,
    id: u64,
}

impl Drop for TrafficTracked {
    fn drop(&mut self) {
        let mut ledger = lock(&self.ledger);
        if let Some(live) = ledger.live.remove(&self.id) {
            live.add_to(&mut ledger.closed, false);
        }
    }
}

fn lock(ledger: &Mutex<Ledger>) -> MutexGuard<'_, Ledger> {
    ledger.lock().unwrap_or_else(PoisonError::into_inner)
}

impl TrafficAccounting {
    /// Tracks a WebTransport connection until the returned guard drops, and returns the client its
    /// streams count under.
    pub(crate) fn track_connection(
        &self,
        client: TrafficClient,
        connection: quinn::Connection,
    ) -> (TrafficClient, TrafficTracked) {
        let mut ledger = lock(&self.0);
        let client = ledger.closed.admit_client(client);
        ledger.closed.add_quic(
            &client,
            QuicTraffic {
                connections: 1,
                ..QuicTraffic::default()
            },
        );
        let tracked = self.track(
            &mut ledger,
            Live::Connection {
                client: client.clone(),
                connection,
            },
        );
        (client, tracked)
    }

    /// Tracks a stream of `client`, as [`Self::track_connection`] returned it, until the guard
    /// drops.
    pub(crate) fn track_stream(
        &self,
        client: TrafficClient,
        kind: TrafficStreamKind,
        counters: Arc<ByteCounters>,
    ) -> TrafficTracked {
        let mut ledger = lock(&self.0);
        self.track(
            &mut ledger,
            Live::Stream {
                client,
                kind,
                counters,
            },
        )
    }

    /// Counts a call and tracks its bodies until the guard drops.
    fn track_call(
        &self,
        client: TrafficClient,
        route: TrafficRoute,
        counters: Arc<ByteCounters>,
    ) -> TrafficTracked {
        let mut ledger = lock(&self.0);
        let client = ledger.closed.admit_client(client);
        let route = ledger.closed.admit_route(&client, route);
        ledger.closed.add_call(
            &client,
            route.clone(),
            CallTraffic {
                calls: 1,
                bytes: TrafficBytes::default(),
            },
        );
        self.track(
            &mut ledger,
            Live::Call {
                client,
                route,
                counters,
            },
        )
    }

    fn track(&self, ledger: &mut Ledger, live: Live) -> TrafficTracked {
        let id = ledger.live_id_next;
        ledger.live_id_next = ledger.live_id_next.wrapping_add(1);
        ledger.live.insert(id, live);
        TrafficTracked {
            ledger: Arc::clone(&self.0),
            id,
        }
    }
}

impl TrafficReader for TrafficAccounting {
    fn read_traffic(&self) -> TrafficUsage {
        let ledger = lock(&self.0);
        let mut usage = ledger.closed.clone();
        for live in ledger.live.values() {
            live.add_to(&mut usage, true);
        }
        usage
    }
}

fn quic_traffic(stats: &quinn::ConnectionStats) -> QuicTraffic {
    QuicTraffic {
        connections: 0,
        datagrams_sent: stats.udp_tx.datagrams,
        datagrams_received: stats.udp_rx.datagrams,
        bytes: TrafficBytes {
            sent: stats.udp_tx.bytes,
            received: stats.udp_rx.bytes,
        },
        ack_frames_sent: stats.frame_tx.acks,
        ack_frames_received: stats.frame_rx.acks,
        lost_packets: stats.path.lost_packets,
        lost_bytes: stats.path.lost_bytes,
    }
}

/// A WebTransport stream's receiving half, counting the bytes it reads.
pub(crate) struct CountedRecvStream {
    stream: wtransport::RecvStream,
    counters: Arc<ByteCounters>,
}

impl CountedRecvStream {
    pub(crate) const fn new(stream: wtransport::RecvStream, counters: Arc<ByteCounters>) -> Self {
        Self { stream, counters }
    }
}

impl AsyncRead for CountedRecvStream {
    fn poll_read(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let filled = buffer.filled().len();
        let poll = Pin::new(&mut this.stream).poll_read(context, buffer);
        if matches!(poll, Poll::Ready(Ok(()))) {
            this.counters
                .add_received(buffer.filled().len().saturating_sub(filled));
        }
        poll
    }
}

/// A WebTransport stream's sending half, counting the bytes it writes.
pub(crate) struct CountedSendStream {
    stream: wtransport::SendStream,
    counters: Arc<ByteCounters>,
}

impl CountedSendStream {
    pub(crate) const fn new(stream: wtransport::SendStream, counters: Arc<ByteCounters>) -> Self {
        Self { stream, counters }
    }

    pub(crate) const fn stream_mut(&mut self) -> &mut wtransport::SendStream {
        &mut self.stream
    }
}

impl AsyncWrite for CountedSendStream {
    fn poll_write(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let poll = Pin::new(&mut this.stream).poll_write(context, buffer);
        if let Poll::Ready(Ok(written)) = poll {
            this.counters.add_sent(written);
        }
        poll
    }

    fn poll_flush(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().stream).poll_flush(context)
    }

    fn poll_shutdown(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().stream).poll_shutdown(context)
    }
}

/// One HTTP call's counters, tracked under the paired device once [`identify_http_client`] names
/// it, or under the request's address when the call ends before it does, as when authentication
/// rejects it.
#[derive(Clone)]
struct HttpCall(Arc<HttpCallEntry>);

struct HttpCallEntry {
    traffic: TrafficAccounting,
    address: Option<IpAddr>,
    route: TrafficRoute,
    counters: Arc<ByteCounters>,
    tracked: Mutex<Option<TrafficTracked>>,
}

impl HttpCall {
    fn identify(&self, device: Option<AuthenticatedDevice>) {
        let mut tracked = self
            .0
            .tracked
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if tracked.is_none() {
            *tracked = Some(self.track(device));
        }
    }

    fn take_tracked(&self) -> TrafficTracked {
        let tracked = self
            .0
            .tracked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        tracked.unwrap_or_else(|| self.track(None))
    }

    fn track(&self, device: Option<AuthenticatedDevice>) -> TrafficTracked {
        self.0.traffic.track_call(
            TrafficClient::identify(device, self.0.address),
            self.0.route.clone(),
            Arc::clone(&self.0.counters),
        )
    }
}

/// Counts each request's and response's body bytes under its client and route, outside
/// connection authentication so the requests it rejects count too.
pub(crate) async fn count_http(
    State(traffic): State<TrafficAccounting>,
    mut request: Request,
    next: Next,
) -> Response {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(peer)| peer.ip());
    let counters = Arc::new(ByteCounters::default());
    let call = HttpCall(Arc::new(HttpCallEntry {
        traffic,
        address: request_address(peer, request.headers()),
        route: request_route(request.uri().path(), request.headers()),
        counters: Arc::clone(&counters),
        tracked: Mutex::new(None),
    }));
    request.extensions_mut().insert(call.clone());
    let request = request.map(|body| {
        Body::new(CountedBody {
            body,
            counters: Arc::clone(&counters),
            direction: BodyDirection::Received,
            _tracked: None,
        })
    });
    let response = next.run(request).await;
    let tracked = call.take_tracked();
    response.map(|body| {
        Body::new(CountedBody {
            body,
            counters,
            direction: BodyDirection::Sent,
            _tracked: Some(tracked),
        })
    })
}

/// Names the paired device a request authenticated as for [`count_http`], inside connection
/// authentication, which resolves it.
pub(crate) async fn identify_http_client(request: Request, next: Next) -> Response {
    if let Some(call) = request.extensions().get::<HttpCall>() {
        let device = request
            .extensions()
            .get::<ConnectionAccess>()
            .or_else(|| {
                request
                    .extensions()
                    .get::<AuthorizedAppGrant>()
                    .map(|grant| &grant.access.connection)
            })
            .and_then(|access| access.device.clone());
        call.identify(device);
    }
    next.run(request).await
}

#[derive(Clone, Copy)]
enum BodyDirection {
    Sent,
    Received,
}

/// A body counting its data frames, which keeps its size hint so responses keep their length.
struct CountedBody {
    body: Body,
    counters: Arc<ByteCounters>,
    direction: BodyDirection,
    /// The call's entry, which moves into the totals once the response body drops.
    _tracked: Option<TrafficTracked>,
}

impl hyper::body::Body for CountedBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let this = self.get_mut();
        let poll = hyper::body::Body::poll_frame(Pin::new(&mut this.body), context);
        if let Poll::Ready(Some(Ok(frame))) = &poll
            && let Some(data) = frame.data_ref()
        {
            match this.direction {
                BodyDirection::Sent => this.counters.add_sent(data.len()),
                BodyDirection::Received => this.counters.add_received(data.len()),
            }
        }
        poll
    }

    fn is_end_stream(&self) -> bool {
        hyper::body::Body::is_end_stream(&self.body)
    }

    fn size_hint(&self) -> SizeHint {
        hyper::body::Body::size_hint(&self.body)
    }
}

/// The client's address: a proxy on this machine, such as Tailscale Serve, names it in
/// `X-Forwarded-For`; the main listener's peers are on this machine and carry no peer address.
fn request_address(peer: Option<IpAddr>, headers: &HeaderMap) -> Option<IpAddr> {
    match peer {
        Some(peer) if !peer.to_canonical().is_loopback() => Some(peer),
        _ => forwarded_address(headers).or(peer),
    }
}

/// The first address `X-Forwarded-For` lists: the client's, ahead of any proxies.
fn forwarded_address(headers: &HeaderMap) -> Option<IpAddr> {
    headers
        .get("x-forwarded-for")?
        .to_str()
        .ok()?
        .split(',')
        .next()?
        .trim()
        .parse()
        .ok()
}

fn request_route(path: &str, headers: &HeaderMap) -> TrafficRoute {
    let grpc = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|content_type| content_type.starts_with("application/grpc"));
    if !grpc {
        return TrafficRoute::Http;
    }
    GrpcMethod::try_new(path).map_or(TrafficRoute::Http, TrafficRoute::Grpc)
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn headers(entries: &[(&'static str, &'static str)]) -> HeaderMap {
        entries
            .iter()
            .map(|(name, value)| {
                (
                    axum::http::HeaderName::from_static(name),
                    HeaderValue::from_static(value),
                )
            })
            .collect()
    }

    #[test]
    fn a_local_proxy_names_the_client_and_other_peers_name_themselves() {
        let forwarded = headers(&[("x-forwarded-for", "100.64.0.7, 127.0.0.1")]);
        let loopback = Some(IpAddr::from([127, 0, 0, 1]));
        let lan = Some(IpAddr::from([192, 168, 1, 9]));
        assert_eq!(
            request_address(loopback, &forwarded),
            Some(IpAddr::from([100, 64, 0, 7]))
        );
        assert_eq!(
            request_address(None, &forwarded),
            Some(IpAddr::from([100, 64, 0, 7]))
        );
        assert_eq!(request_address(lan, &forwarded), lan);
        assert_eq!(request_address(loopback, &HeaderMap::new()), loopback);
        assert_eq!(
            request_address(None, &headers(&[("x-forwarded-for", "not an address")])),
            None
        );
    }

    #[test]
    fn grpc_requests_count_under_their_method_and_others_as_http() {
        let grpc_web = headers(&[("content-type", "application/grpc-web+proto")]);
        assert_eq!(
            request_route("/mimux.v1.UsageService/GetUsage", &grpc_web),
            TrafficRoute::Grpc(GrpcMethod::try_new("/mimux.v1.UsageService/GetUsage").unwrap())
        );
        assert_eq!(
            request_route("/not/a/method", &grpc_web),
            TrafficRoute::Http
        );
        assert_eq!(
            request_route(
                "/mimux.v1.UsageService/GetUsage",
                &headers(&[("content-type", "text/html")])
            ),
            TrafficRoute::Http
        );
    }
}
