//! Authenticated WebTransport sessions and feature stream dispatch.

use std::{collections::HashMap, net::SocketAddr, sync::Arc, time::Duration};

use futures_util::{SinkExt as _, StreamExt as _};
use held_updates::answer_held;
use mimux_models::{
    connections::ConnectionOrigin,
    resource_monitors::traffic::{TrafficClient, TrafficStreamKind},
};
use mimux_wire::{
    feed_fingerprint::FeedFingerprint,
    feed_frames::{FeedCompression, FeedFrameEncoder},
    pb,
    streaming::codec::FrameCodec,
};
use prost::Message as _;
use tokio::sync::{Mutex, Semaphore};
use tonic::Status;
use wtransport::{Endpoint, Identity, ServerConfig};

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

struct Certificates {
    current: Identity,
    next: Identity,
}

pub(crate) struct TransportRuntime {
    endpoint: Endpoint<wtransport::endpoint::endpoint_side::Server>,
    address: SocketAddr,
    certificates: Mutex<Certificates>,
    tickets: Mutex<HashMap<String, Ticket>>,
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
/// peers' values: Chromium advertises 30 seconds, or 300 under its longer-timeout feature, and
/// Safari keeps Network.framework's undocumented default. Terminal streams of a vanished peer,
/// and their multiplexer clients, end this long after its last packet; a hidden page detaches
/// its terminal streams sooner if its scripts still run.
const QUIC_IDLE_TIMEOUT: Duration = Duration::from_secs(300);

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
        }))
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
        })
    }

    pub(crate) async fn run(
        self: Arc<Self>,
        state: AppState,
        security: ConnectionSecurity,
        shutdown: tokio_util::sync::CancellationToken,
    ) {
        let admission = Arc::new(Semaphore::new(64));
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
                    let Ok(permit) = admission.clone().try_acquire_owned() else { drop(incoming); continue; };
                    let runtime = self.clone();
                    let state = state.clone();
                    let security = security.clone();
                    workers.spawn(async move {
                        let _permit = permit;
                        let Ok(Ok(request)) = tokio::time::timeout(Duration::from_secs(5), incoming).await else { return; };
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

    async fn accept(
        &self,
        request: wtransport::endpoint::SessionRequest,
        state: AppState,
        security: ConnectionSecurity,
    ) {
        let url = url::Url::parse(&format!("https://localhost{}", request.path()));
        let ticket_key = url
            .ok()
            .filter(|url| url.path() == "/streams")
            .and_then(|url| {
                url.query_pairs()
                    .find(|(key, _)| key == "ticket")
                    .map(|(_, value)| value.into_owned())
            });
        let ticket = match ticket_key {
            Some(key) => self.tickets.lock().await.remove(&key),
            None => None,
        };
        let Some(ticket) = ticket.filter(|ticket| {
            ticket.expires > tokio::time::Instant::now()
                && !ticket.access.cancellation.is_cancelled()
                && request.origin() == Some(ticket.origin.as_str())
        }) else {
            request.forbidden().await;
            return;
        };
        let Ok(connection) = request.accept().await else {
            return;
        };
        let (client, _tracked) = state.traffic.track_connection(
            TrafficClient::identify(
                ticket.access.device.clone(),
                Some(connection.remote_address().ip()),
            ),
            connection.quic_connection().clone(),
        );
        let mut streams = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                () = ticket.access.cancellation.cancelled() => break,
                _ = streams.join_next(), if !streams.is_empty() => {},
                incoming = connection.accept_bi() => {
                    let Ok((send, receive)) = incoming else { break; };
                    if streams.len() >= 64 { drop((send, receive)); continue; }
                    let counters = Arc::new(ByteCounters::default());
                    let socket = StreamSocket {
                        reader: StreamReader::new(CountedRecvStream::new(receive, Arc::clone(&counters)), FrameCodec),
                        writer: StreamWriter::new(CountedSendStream::new(send, Arc::clone(&counters)), FrameCodec),
                    };
                    let state = state.clone();
                    let security = security.clone();
                    let access = ticket.access.clone();
                    let traffic = StreamTraffic { client: client.clone(), counters };
                    streams.spawn(dispatch(socket, state, security, access, traffic));
                }
            }
        }
        connection.close(wtransport::VarInt::from_u32(0), b"connection closed");
        drain_workers(&mut streams).await;
    }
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
) {
    let (request, compression) = read_stream_open(&mut socket).await;
    let feed = FeedFrameEncoder::new(compression);
    let _tracked = state.traffic.track_stream(
        traffic.client,
        stream_kind(request.as_ref()),
        traffic.counters,
    );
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
            forward_updates(
                socket,
                feed,
                workspace::watch(&state, &access, request).await,
            )
            .await;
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
        _ => {}
    }
}

/// The request a stream's first frame opens and the feed compression it asks for; a frame that
/// is not a `StreamOpen` resets the stream.
async fn read_stream_open(
    socket: &mut StreamSocket,
) -> (Option<pb::stream_open::Request>, FeedCompression) {
    let opened = tokio::time::timeout(Duration::from_secs(5), socket.reader.next())
        .await
        .ok()
        .flatten()
        .and_then(Result::ok)
        .map(pb::StreamOpen::decode);
    match opened {
        Some(Ok(open)) => {
            let compression = FeedCompression::requested(&open);
            (open.request, compression)
        }
        Some(Err(_)) => {
            reset_stream(&mut socket.writer);
            (None, FeedCompression::Off)
        }
        None => (None, FeedCompression::Off),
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
                    Some(Ok(update)) => {
                        let frame = match feed.encode(&update) {
                            Ok(frame) => frame,
                            Err(error) => break Err(Status::internal(error.to_string())),
                        };
                        if !matches!(tokio::time::timeout(Duration::from_secs(5), socket.writer.send(frame)).await, Ok(Ok(()))) { return; }
                    },
                    Some(Err(error)) => break Err(error),
                    None => break Ok(()),
                }
            }
        },
    };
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
