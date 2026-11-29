//! What the server exchanged with each client: the application bytes of each WebTransport stream
//! kind and gRPC method, and its QUIC connections' own packet counts. Sent counts what went to
//! the client and received what came from it.

use std::{
    fmt::{self, Display, Formatter},
    net::IpAddr,
};

use thiserror::Error;

use super::{ByteCount, plural};
use crate::connections::AuthenticatedDevice;

/// The clients a tally keeps apart; later ones count together as other clients.
pub const TRAFFIC_CLIENTS_MAX: usize = 16;
/// The routes one client's tally keeps apart; later ones count together as other methods.
pub const TRAFFIC_ROUTES_PER_CLIENT_MAX: usize = 32;

/// Who the server exchanged traffic with.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TrafficClient {
    Device(AuthenticatedDevice),
    /// A peer on this machine without a device credential, such as mimux-gui, the CLI, or an MCP
    /// server.
    Local,
    /// A peer without a device credential by its address, such as another box calling with the
    /// host credential.
    Address(IpAddr),
    /// The clients past those a tally keeps apart.
    Others,
}

impl TrafficClient {
    /// The paired device whose credential the client sent, or else its address, with this
    /// machine's own addresses and an unknown one counting as local.
    #[must_use]
    pub fn identify(device: Option<AuthenticatedDevice>, address: Option<IpAddr>) -> Self {
        match (device, address) {
            (Some(device), _) => Self::Device(device),
            (None, Some(address)) if !address.to_canonical().is_loopback() => {
                Self::Address(address.to_canonical())
            }
            (None, _) => Self::Local,
        }
    }
}

impl Display for TrafficClient {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Device(device) => write!(formatter, "{} (paired device)", device.label.as_str()),
            Self::Local => formatter.write_str("local"),
            Self::Address(address) => write!(formatter, "{address}"),
            Self::Others => formatter.write_str("other clients"),
        }
    }
}

/// What a WebTransport stream carried, by the request that opened it.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum TrafficStreamKind {
    Terminal,
    Activity,
    ProfileTabs,
    SystemSettings,
    CatalogChanges,
    RemoteHosts,
    Agents,
    AppItems,
    Usage,
    PhoneCard,
    Workspace,
    GitBranches,
    TaskChanges,
    Pairing,
    /// The stream on which a client's heartbeats are echoed.
    ConnectionHeartbeat,
    /// A stream whose opening request was missing, unreadable, or unknown.
    Unopened,
}

impl TrafficStreamKind {
    pub const ALL: [Self; 16] = [
        Self::Terminal,
        Self::Activity,
        Self::ProfileTabs,
        Self::SystemSettings,
        Self::CatalogChanges,
        Self::RemoteHosts,
        Self::Agents,
        Self::AppItems,
        Self::Usage,
        Self::PhoneCard,
        Self::Workspace,
        Self::GitBranches,
        Self::TaskChanges,
        Self::Pairing,
        Self::ConnectionHeartbeat,
        Self::Unopened,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
            Self::Activity => "activity",
            Self::ProfileTabs => "profile_tabs",
            Self::SystemSettings => "system_settings",
            Self::CatalogChanges => "catalog_changes",
            Self::RemoteHosts => "remote_hosts",
            Self::Agents => "agents",
            Self::AppItems => "app_items",
            Self::Usage => "usage",
            Self::PhoneCard => "phone_card",
            Self::Workspace => "workspace",
            Self::GitBranches => "git_branches",
            Self::TaskChanges => "task_changes",
            Self::Pairing => "pairing",
            Self::ConnectionHeartbeat => "connection_heartbeat",
            Self::Unopened => "unopened",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == name)
    }

    const fn index(self) -> usize {
        self as usize
    }
}

/// A gRPC method by its path, such as `/mimux.v1.TerminalSessionService/ListTerminalSessions`.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct GrpcMethod(String);

impl GrpcMethod {
    pub const BYTES_MAX: usize = 128;

    /// Accepts `/<service>/<method>` whose parts are non-empty and hold only ASCII letters,
    /// digits, `.`, and `_`.
    ///
    /// # Errors
    ///
    /// Fails for any other path, or one longer than [`Self::BYTES_MAX`].
    pub fn try_new(path: &str) -> Result<Self, GrpcMethodError> {
        let part_valid = |part: &str| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_'))
        };
        let valid = path.len() <= Self::BYTES_MAX
            && path
                .strip_prefix('/')
                .and_then(|rest| rest.split_once('/'))
                .is_some_and(|(service, method)| part_valid(service) && part_valid(method));
        if valid {
            Ok(Self(path.to_owned()))
        } else {
            Err(GrpcMethodError)
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Its service without the package, and its method, such as
/// `TerminalSessionService/ListTerminalSessions`.
impl Display for GrpcMethod {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        let path = self.0.trim_start_matches('/');
        let unqualified = path
            .split_once('/')
            .and_then(|(service, _)| service.rfind('.').map(|dot| &path[dot + 1..]))
            .unwrap_or(path);
        formatter.write_str(unqualified)
    }
}

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
#[error("a gRPC method path is /<service>/<method>")]
pub struct GrpcMethodError;

/// What an HTTP request asked for.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum TrafficRoute {
    Grpc(GrpcMethod),
    /// Requests other than gRPC calls, such as the app's files, previews, and mounted apps.
    Http,
    /// The methods past those one client's tally keeps apart.
    OtherMethods,
}

impl Display for TrafficRoute {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Grpc(method) => method.fmt(formatter),
            Self::Http => formatter.write_str("other HTTP"),
            Self::OtherMethods => formatter.write_str("other methods"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TrafficBytes {
    pub sent: u64,
    pub received: u64,
}

impl TrafficBytes {
    #[must_use]
    pub const fn saturating_add(self, other: Self) -> Self {
        Self {
            sent: self.sent.saturating_add(other.sent),
            received: self.received.saturating_add(other.received),
        }
    }

    #[must_use]
    pub const fn saturating_sub(self, earlier: Self) -> Self {
        Self {
            sent: self.sent.saturating_sub(earlier.sent),
            received: self.received.saturating_sub(earlier.received),
        }
    }

    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.sent == 0 && self.received == 0
    }

    /// The larger of each direction.
    #[must_use]
    pub fn max(self, other: Self) -> Self {
        Self {
            sent: self.sent.max(other.sent),
            received: self.received.max(other.received),
        }
    }
}

impl Display for TrafficBytes {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "sent {}, received {}",
            ByteCount(self.sent),
            ByteCount(self.received)
        )
    }
}

/// The calls of one route: request bodies received and response bodies sent.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CallTraffic {
    pub calls: u64,
    pub bytes: TrafficBytes,
}

impl CallTraffic {
    #[must_use]
    pub const fn saturating_add(self, other: Self) -> Self {
        Self {
            calls: self.calls.saturating_add(other.calls),
            bytes: self.bytes.saturating_add(other.bytes),
        }
    }

    #[must_use]
    pub const fn saturating_sub(self, earlier: Self) -> Self {
        Self {
            calls: self.calls.saturating_sub(earlier.calls),
            bytes: self.bytes.saturating_sub(earlier.bytes),
        }
    }

    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.calls == 0 && self.bytes.is_zero()
    }
}

/// What QUIC itself sent and received for a client's WebTransport connections: every UDP
/// datagram with its headers, acknowledgements, and retransmissions.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct QuicTraffic {
    /// The connections that opened.
    pub connections: u64,
    pub datagrams_sent: u64,
    pub datagrams_received: u64,
    /// UDP payload bytes.
    pub bytes: TrafficBytes,
    pub ack_frames_sent: u64,
    pub ack_frames_received: u64,
    /// Packets the server sent that the client never acknowledged.
    pub lost_packets: u64,
    pub lost_bytes: u64,
}

impl QuicTraffic {
    #[must_use]
    pub const fn saturating_add(self, other: Self) -> Self {
        Self {
            connections: self.connections.saturating_add(other.connections),
            datagrams_sent: self.datagrams_sent.saturating_add(other.datagrams_sent),
            datagrams_received: self
                .datagrams_received
                .saturating_add(other.datagrams_received),
            bytes: self.bytes.saturating_add(other.bytes),
            ack_frames_sent: self.ack_frames_sent.saturating_add(other.ack_frames_sent),
            ack_frames_received: self
                .ack_frames_received
                .saturating_add(other.ack_frames_received),
            lost_packets: self.lost_packets.saturating_add(other.lost_packets),
            lost_bytes: self.lost_bytes.saturating_add(other.lost_bytes),
        }
    }

    #[must_use]
    pub const fn saturating_sub(self, earlier: Self) -> Self {
        Self {
            connections: self.connections.saturating_sub(earlier.connections),
            datagrams_sent: self.datagrams_sent.saturating_sub(earlier.datagrams_sent),
            datagrams_received: self
                .datagrams_received
                .saturating_sub(earlier.datagrams_received),
            bytes: self.bytes.saturating_sub(earlier.bytes),
            ack_frames_sent: self.ack_frames_sent.saturating_sub(earlier.ack_frames_sent),
            ack_frames_received: self
                .ack_frames_received
                .saturating_sub(earlier.ack_frames_received),
            lost_packets: self.lost_packets.saturating_sub(earlier.lost_packets),
            lost_bytes: self.lost_bytes.saturating_sub(earlier.lost_bytes),
        }
    }

    #[must_use]
    pub fn is_zero(self) -> bool {
        self == Self::default()
    }
}

impl Display for QuicTraffic {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} datagrams sent ({}), {} received ({}), acks {} sent and {} received, {} {} lost \
             ({}), {} {}",
            self.datagrams_sent,
            ByteCount(self.bytes.sent),
            self.datagrams_received,
            ByteCount(self.bytes.received),
            self.ack_frames_sent,
            self.ack_frames_received,
            self.lost_packets,
            plural_u64(self.lost_packets, "packet", "packets"),
            ByteCount(self.lost_bytes),
            self.connections,
            plural_u64(self.connections, "connection", "connections"),
        )
    }
}

const fn plural_u64(count: u64, one: &'static str, many: &'static str) -> &'static str {
    if count == 1 { one } else { many }
}

/// One client's traffic.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientTraffic {
    client: TrafficClient,
    streams: [TrafficBytes; TrafficStreamKind::ALL.len()],
    routes: Vec<(TrafficRoute, CallTraffic)>,
    quic: QuicTraffic,
    sessions_open: u32,
}

impl ClientTraffic {
    fn new(client: TrafficClient) -> Self {
        Self {
            client,
            streams: [TrafficBytes::default(); TrafficStreamKind::ALL.len()],
            routes: Vec::new(),
            quic: QuicTraffic::default(),
            sessions_open: 0,
        }
    }

    #[must_use]
    pub const fn client(&self) -> &TrafficClient {
        &self.client
    }

    /// Each stream kind that carried bytes, in [`TrafficStreamKind::ALL`] order.
    pub fn streams(&self) -> impl Iterator<Item = (TrafficStreamKind, TrafficBytes)> + '_ {
        TrafficStreamKind::ALL
            .into_iter()
            .map(|kind| (kind, self.streams[kind.index()]))
            .filter(|(_, bytes)| !bytes.is_zero())
    }

    /// Each route it called, in the order it first called them.
    #[must_use]
    pub fn routes(&self) -> &[(TrafficRoute, CallTraffic)] {
        &self.routes
    }

    #[must_use]
    pub const fn quic(&self) -> QuicTraffic {
        self.quic
    }

    /// Its WebTransport sessions open when the tally was read.
    #[must_use]
    pub const fn sessions_open(&self) -> u32 {
        self.sessions_open
    }

    #[must_use]
    pub fn stream_bytes(&self) -> TrafficBytes {
        self.streams
            .iter()
            .fold(TrafficBytes::default(), |total, bytes| {
                total.saturating_add(*bytes)
            })
    }

    #[must_use]
    pub fn calls(&self) -> CallTraffic {
        self.routes
            .iter()
            .fold(CallTraffic::default(), |total, (_, call)| {
                total.saturating_add(*call)
            })
    }

    /// The application bytes of its streams and calls.
    #[must_use]
    pub fn bytes(&self) -> TrafficBytes {
        self.stream_bytes().saturating_add(self.calls().bytes)
    }

    fn is_idle(&self) -> bool {
        self.sessions_open == 0
            && self.quic.is_zero()
            && self.streams.iter().all(|bytes| bytes.is_zero())
            && self.routes.iter().all(|(_, call)| call.is_zero())
    }

    /// What changed since `before`, its earlier reading; open sessions are this reading's.
    fn since(&self, before: Option<&Self>) -> Self {
        let before_route = |route: &TrafficRoute| {
            before
                .and_then(|before| before.routes.iter().find(|(known, _)| known == route))
                .map_or_else(CallTraffic::default, |(_, call)| *call)
        };
        let mut change = Self::new(self.client.clone());
        for (index, bytes) in self.streams.iter().enumerate() {
            let earlier = before.map_or_else(TrafficBytes::default, |before| before.streams[index]);
            change.streams[index] = bytes.saturating_sub(earlier);
        }
        change.routes = self
            .routes
            .iter()
            .map(|(route, call)| (route.clone(), call.saturating_sub(before_route(route))))
            .filter(|(_, call)| !call.is_zero())
            .collect();
        change.quic = self
            .quic
            .saturating_sub(before.map_or_else(QuicTraffic::default, |before| before.quic));
        change.sessions_open = self.sessions_open;
        change
    }

    fn route(&mut self, route: TrafficRoute) -> &mut CallTraffic {
        let index = self.route_index(route);
        &mut self.routes[index].1
    }

    fn route_index(&mut self, route: TrafficRoute) -> usize {
        match self.routes.iter().position(|(known, _)| *known == route) {
            Some(index) => index,
            None if self.routes.len() < TRAFFIC_ROUTES_PER_CLIENT_MAX
                || route == TrafficRoute::OtherMethods =>
            {
                self.routes.push((route, CallTraffic::default()));
                self.routes.len() - 1
            }
            None => self.route_index(TrafficRoute::OtherMethods),
        }
    }
}

/// Traffic by client, keeping [`TRAFFIC_CLIENTS_MAX`] clients and
/// [`TRAFFIC_ROUTES_PER_CLIENT_MAX`] routes per client apart in the order they first arrived
/// and counting later ones together.
///
/// A server's running tally only grows, so a client or route keeps the place it was first given;
/// [`Self::since`] then compares two readings place by place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrafficUsage {
    clients: Vec<ClientTraffic>,
}

impl TrafficUsage {
    #[must_use]
    pub fn clients(&self) -> &[ClientTraffic] {
        &self.clients
    }

    /// Whether no client exchanged anything or holds a session open.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.clients.iter().all(ClientTraffic::is_idle)
    }

    /// Gives `client` its place, and returns the client its traffic counts under: itself, or
    /// other clients once the tally keeps as many apart as it can.
    pub fn admit_client(&mut self, client: TrafficClient) -> TrafficClient {
        if self.entry(&client).client == client {
            client
        } else {
            TrafficClient::Others
        }
    }

    /// Gives `route` its place under the admitted `client`, and returns the route its calls count
    /// under: itself, or other methods once the client's tally keeps as many apart as it can.
    pub fn admit_route(&mut self, client: &TrafficClient, route: TrafficRoute) -> TrafficRoute {
        let entry = self.entry(client);
        let index = entry.route_index(route);
        entry.routes[index].0.clone()
    }

    pub fn add_stream(
        &mut self,
        client: &TrafficClient,
        kind: TrafficStreamKind,
        bytes: TrafficBytes,
    ) {
        let counted = &mut self.entry(client).streams[kind.index()];
        *counted = counted.saturating_add(bytes);
    }

    pub fn add_call(&mut self, client: &TrafficClient, route: TrafficRoute, call: CallTraffic) {
        let counted = self.entry(client).route(route);
        *counted = counted.saturating_add(call);
    }

    pub fn add_quic(&mut self, client: &TrafficClient, quic: QuicTraffic) {
        let entry = self.entry(client);
        entry.quic = entry.quic.saturating_add(quic);
    }

    pub fn add_sessions_open(&mut self, client: &TrafficClient, sessions: u32) {
        let entry = self.entry(client);
        entry.sessions_open = entry.sessions_open.saturating_add(sessions);
    }

    /// Adds every count of `other`, as summing a recording's intervals does.
    pub fn add_usage(&mut self, other: &Self) {
        for traffic in &other.clients {
            self.add_client(traffic);
        }
    }

    /// What changed since `earlier`, a reading of the same running tally, leaving out clients
    /// that exchanged nothing and hold no session open; open sessions are this reading's.
    #[must_use]
    pub fn since(&self, earlier: &Self) -> Self {
        let clients = self
            .clients
            .iter()
            .map(|traffic| {
                traffic.since(
                    earlier
                        .clients
                        .iter()
                        .find(|before| before.client == traffic.client),
                )
            })
            .filter(|change| !change.is_idle())
            .collect();
        Self { clients }
    }

    fn add_client(&mut self, traffic: &ClientTraffic) {
        let client = &traffic.client;
        for (kind, bytes) in traffic.streams() {
            self.add_stream(client, kind, bytes);
        }
        for (route, call) in &traffic.routes {
            self.add_call(client, route.clone(), *call);
        }
        self.add_quic(client, traffic.quic);
        self.add_sessions_open(client, traffic.sessions_open);
    }

    fn entry(&mut self, client: &TrafficClient) -> &mut ClientTraffic {
        let index = match self
            .clients
            .iter()
            .position(|known| known.client == *client)
        {
            Some(index) => index,
            None if self.clients.len() < TRAFFIC_CLIENTS_MAX
                || *client == TrafficClient::Others =>
            {
                self.clients.push(ClientTraffic::new(client.clone()));
                self.clients.len() - 1
            }
            None => return self.entry(&TrafficClient::Others),
        };
        &mut self.clients[index]
    }
}

/// What a recording's samples measured of traffic.
#[derive(Clone, Debug, PartialEq)]
pub struct TrafficSummary {
    /// Every interval's changes summed.
    pub usage: TrafficUsage,
    /// The samples that measured traffic.
    pub intervals: u32,
    /// Each client's most application bytes in one interval, each way.
    peaks: Vec<(TrafficClient, TrafficBytes)>,
}

impl TrafficSummary {
    /// Sums each sample's changes; absent when no sample measured traffic.
    #[must_use]
    pub fn new<'interval>(
        intervals: impl IntoIterator<Item = &'interval TrafficUsage>,
    ) -> Option<Self> {
        let mut summary = Self {
            usage: TrafficUsage::default(),
            intervals: 0,
            peaks: Vec::new(),
        };
        for interval in intervals {
            summary.intervals = summary.intervals.saturating_add(1);
            summary.usage.add_usage(interval);
            for traffic in interval.clients() {
                let client = summary.usage.admit_client(traffic.client().clone());
                let bytes = traffic.bytes();
                match summary.peaks.iter_mut().find(|(known, _)| *known == client) {
                    Some((_, peak)) => *peak = peak.max(bytes),
                    None => summary.peaks.push((client, bytes)),
                }
            }
        }
        (summary.intervals > 0).then_some(summary)
    }

    /// The client's most application bytes in one interval, each way.
    #[must_use]
    pub fn peak(&self, client: &TrafficClient) -> Option<TrafficBytes> {
        self.peaks
            .iter()
            .find(|(known, _)| known == client)
            .map(|(_, peak)| *peak)
    }
}

/// How many of a client's busiest routes its text lists.
const ROUTES_SHOWN_PER_CLIENT_MAX: usize = 8;

/// Writes each client, busiest first, with its busiest routes; `peak` names a client's largest
/// interval in a report.
pub(crate) fn write_clients(
    formatter: &mut Formatter<'_>,
    usage: &TrafficUsage,
    peak: impl Fn(&TrafficClient) -> Option<TrafficBytes>,
) -> fmt::Result {
    let mut clients = usage
        .clients()
        .iter()
        .filter(|traffic| !traffic.is_idle())
        .collect::<Vec<_>>();
    clients.sort_by_key(|traffic| {
        let bytes = traffic.bytes();
        std::cmp::Reverse(bytes.sent.saturating_add(bytes.received))
    });
    for traffic in clients {
        write_client(formatter, traffic, peak(&traffic.client))?;
    }
    Ok(())
}

fn write_client(
    formatter: &mut Formatter<'_>,
    traffic: &ClientTraffic,
    peak: Option<TrafficBytes>,
) -> fmt::Result {
    write!(formatter, "- {}: {}", traffic.client, traffic.bytes())?;
    if let Some(peak) = peak {
        write!(
            formatter,
            ", peak interval sent {} and received {}",
            ByteCount(peak.sent),
            ByteCount(peak.received)
        )?;
    }
    if traffic.sessions_open > 0 {
        write!(
            formatter,
            ", {} open {}",
            traffic.sessions_open,
            plural(traffic.sessions_open, "session", "sessions")
        )?;
    }
    writeln!(formatter)?;
    if !traffic.quic.is_zero() {
        writeln!(formatter, "  quic: {}", traffic.quic)?;
    }
    let streams = traffic
        .streams()
        .map(|(kind, bytes)| format!("{} {bytes}", kind.as_str()))
        .collect::<Vec<_>>();
    if !streams.is_empty() {
        writeln!(formatter, "  streams: {}", streams.join("; "))?;
    }
    write_routes(formatter, traffic)
}

fn write_routes(formatter: &mut Formatter<'_>, traffic: &ClientTraffic) -> fmt::Result {
    let calls = traffic.calls();
    if calls.is_zero() {
        return Ok(());
    }
    writeln!(formatter, "  calls: {}, {}", calls.calls, calls.bytes)?;
    let mut routes = traffic
        .routes
        .iter()
        .filter(|(_, call)| !call.is_zero())
        .collect::<Vec<_>>();
    routes.sort_by_key(|(_, call)| {
        std::cmp::Reverse(call.bytes.sent.saturating_add(call.bytes.received))
    });
    let hidden = routes.len().saturating_sub(ROUTES_SHOWN_PER_CLIENT_MAX);
    for (route, call) in routes.into_iter().take(ROUTES_SHOWN_PER_CLIENT_MAX) {
        writeln!(
            formatter,
            "  - {route}: {} {}, {}",
            call.calls,
            plural_u64(call.calls, "call", "calls"),
            call.bytes
        )?;
    }
    if hidden > 0 {
        writeln!(formatter, "  - and {hidden} more")?;
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;
    use crate::connections::{ConnectionLabel, PairedDeviceId};

    fn address(text: &str) -> TrafficClient {
        TrafficClient::Address(text.parse().unwrap())
    }

    fn bytes(sent: u64, received: u64) -> TrafficBytes {
        TrafficBytes { sent, received }
    }

    fn method(path: &str) -> TrafficRoute {
        TrafficRoute::Grpc(GrpcMethod::try_new(path).unwrap())
    }

    #[test]
    fn clients_are_their_device_or_else_their_address_with_this_machine_local() {
        let device = AuthenticatedDevice {
            id: PairedDeviceId::parse("a".repeat(32)).unwrap(),
            label: ConnectionLabel::parse("iphone".to_owned()).unwrap(),
        };
        let identify = |device: Option<&AuthenticatedDevice>, address: Option<&str>| {
            TrafficClient::identify(device.cloned(), address.map(|text| text.parse().unwrap()))
        };
        assert_eq!(
            identify(Some(&device), Some("127.0.0.1")),
            TrafficClient::Device(device.clone())
        );
        assert_eq!(identify(None, Some("100.64.0.7")), address("100.64.0.7"));
        assert_eq!(
            identify(None, Some("::ffff:192.168.1.9")),
            address("192.168.1.9")
        );
        for local in [
            Some("127.0.0.1"),
            Some("::1"),
            Some("::ffff:127.0.0.1"),
            None,
        ] {
            assert_eq!(identify(None, local), TrafficClient::Local, "{local:?}");
        }
    }

    #[test]
    fn grpc_methods_are_service_and_method_paths() {
        let method =
            GrpcMethod::try_new("/mimux.v1.TerminalSessionService/ListTerminalSessions").unwrap();
        assert_eq!(
            method.to_string(),
            "TerminalSessionService/ListTerminalSessions"
        );
        assert_eq!(
            GrpcMethod::try_new("/Health/Check").unwrap().to_string(),
            "Health/Check"
        );
        for invalid in [
            "",
            "/",
            "/service",
            "/service/",
            "//method",
            "service/method",
            "/a/b/c",
            "/a b/c",
        ] {
            assert_eq!(
                GrpcMethod::try_new(invalid),
                Err(GrpcMethodError),
                "{invalid}"
            );
        }
        let long = format!("/{}/m", "s".repeat(GrpcMethod::BYTES_MAX));
        assert_eq!(GrpcMethod::try_new(&long), Err(GrpcMethodError));
    }

    #[test]
    fn clients_and_routes_past_the_bounds_count_together_in_a_stable_place() {
        let mut usage = TrafficUsage::default();
        for index in 0..TRAFFIC_CLIENTS_MAX {
            let client = address(&format!("10.0.0.{index}"));
            assert_eq!(usage.admit_client(client.clone()), client);
        }
        assert_eq!(
            usage.admit_client(address("10.0.1.1")),
            TrafficClient::Others
        );
        usage.add_stream(
            &address("10.0.1.2"),
            TrafficStreamKind::Terminal,
            bytes(5, 1),
        );
        usage.add_stream(
            &address("10.0.0.3"),
            TrafficStreamKind::Terminal,
            bytes(7, 0),
        );
        assert_eq!(usage.clients().len(), TRAFFIC_CLIENTS_MAX + 1);
        let others = usage.clients().last().unwrap();
        assert_eq!(others.client(), &TrafficClient::Others);
        assert_eq!(others.stream_bytes(), bytes(5, 1));
        assert_eq!(usage.clients()[3].stream_bytes(), bytes(7, 0));

        let client = TrafficClient::Local;
        for index in 0..TRAFFIC_ROUTES_PER_CLIENT_MAX {
            let route = method(&format!("/s/m{index}"));
            assert_eq!(usage.admit_route(&client, route.clone()), route);
        }
        assert_eq!(
            usage.admit_route(&client, method("/s/late")),
            TrafficRoute::OtherMethods
        );
        usage.add_call(
            &client,
            method("/s/later"),
            CallTraffic {
                calls: 1,
                bytes: bytes(3, 2),
            },
        );
        usage.add_call(
            &client,
            TrafficRoute::Http,
            CallTraffic {
                calls: 2,
                bytes: bytes(9, 0),
            },
        );
        assert_eq!(usage.admit_client(client), TrafficClient::Others);
        let others = usage.clients().last().unwrap();
        assert_eq!(others.routes().len(), TRAFFIC_ROUTES_PER_CLIENT_MAX + 1);
        assert_eq!(
            others.routes().last().unwrap(),
            &(
                TrafficRoute::OtherMethods,
                CallTraffic {
                    calls: 3,
                    bytes: bytes(12, 2)
                }
            )
        );
    }

    #[test]
    fn changes_since_an_earlier_reading_count_new_clients_whole_and_leave_out_idle_ones() {
        let phone = address("100.64.0.7");
        let mut earlier = TrafficUsage::default();
        earlier.add_stream(&phone, TrafficStreamKind::Terminal, bytes(100, 10));
        earlier.add_call(
            &phone,
            method("/s/m"),
            CallTraffic {
                calls: 1,
                bytes: bytes(5, 50),
            },
        );
        earlier.add_stream(
            &TrafficClient::Local,
            TrafficStreamKind::Agents,
            bytes(1, 1),
        );
        earlier.add_quic(
            &phone,
            QuicTraffic {
                connections: 1,
                datagrams_sent: 4,
                ..QuicTraffic::default()
            },
        );
        earlier.add_sessions_open(&phone, 1);

        let mut later = earlier.clone();
        later.add_stream(&phone, TrafficStreamKind::Terminal, bytes(40, 4));
        later.add_call(
            &phone,
            method("/s/n"),
            CallTraffic {
                calls: 2,
                bytes: bytes(6, 60),
            },
        );
        later.add_quic(
            &phone,
            QuicTraffic {
                datagrams_sent: 3,
                ..QuicTraffic::default()
            },
        );
        later.add_stream(&address("10.0.0.2"), TrafficStreamKind::Usage, bytes(8, 0));

        let changes = later.since(&earlier);
        assert_eq!(changes.clients().len(), 2, "{changes:?}");
        let phone_change = &changes.clients()[0];
        assert_eq!(
            phone_change.streams().collect::<Vec<_>>(),
            [(TrafficStreamKind::Terminal, bytes(40, 4))]
        );
        assert_eq!(
            phone_change.routes(),
            [(
                method("/s/n"),
                CallTraffic {
                    calls: 2,
                    bytes: bytes(6, 60)
                }
            )]
        );
        assert_eq!(
            phone_change.quic(),
            QuicTraffic {
                datagrams_sent: 3,
                ..QuicTraffic::default()
            }
        );
        assert_eq!(phone_change.sessions_open(), 1);
        assert_eq!(changes.clients()[1].stream_bytes(), bytes(8, 0));

        let mut summed = earlier.clone();
        summed.add_usage(&changes);
        assert_eq!(summed.clients()[0].bytes(), later.clients()[0].bytes());
        assert!(
            later
                .since(&later)
                .clients()
                .iter()
                .all(|client| client.sessions_open() > 0)
        );
    }

    #[test]
    fn summaries_sum_intervals_and_keep_each_client_busiest_one() {
        let phone = address("100.64.0.7");
        let interval = |sent: u64, received: u64| {
            let mut usage = TrafficUsage::default();
            usage.add_stream(&phone, TrafficStreamKind::Terminal, bytes(sent, received));
            usage
        };
        assert_eq!(TrafficSummary::new([]), None);
        let intervals = [interval(10, 7), interval(30, 1), interval(5, 2)];
        let summary = TrafficSummary::new(&intervals).unwrap();
        assert_eq!(summary.intervals, 3);
        assert_eq!(summary.usage.clients()[0].bytes(), bytes(45, 10));
        assert_eq!(summary.peak(&phone), Some(bytes(30, 7)));
        assert_eq!(summary.peak(&TrafficClient::Local), None);
    }
}
