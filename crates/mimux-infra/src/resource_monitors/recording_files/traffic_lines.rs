//! The traffic a sample line holds: each client's changes since the previous sample.

use std::net::IpAddr;

use anyhow::Context as _;
use mimux_models::{
    connections::{AuthenticatedDevice, ConnectionLabel, PairedDeviceId},
    resource_monitors::traffic::{
        CallTraffic, ClientTraffic, GrpcMethod, QuicTraffic, TrafficBytes, TrafficClient,
        TrafficRoute, TrafficStreamKind, TrafficUsage,
    },
};
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
pub(super) struct ClientTrafficLine {
    client: ClientLine,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    streams: Vec<StreamLine>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    calls: Vec<CallLine>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quic: Option<QuicLine>,
    #[serde(default, skip_serializing_if = "super::is_zero")]
    sessions_open: u32,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum ClientLine {
    Device { id: String, label: String },
    Local,
    Address(IpAddr),
    Others,
}

#[derive(Deserialize, Serialize)]
struct StreamLine {
    kind: String,
    sent: u64,
    received: u64,
}

#[derive(Deserialize, Serialize)]
struct CallLine {
    route: RouteLine,
    calls: u64,
    sent: u64,
    received: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum RouteLine {
    Grpc(String),
    Http,
    OtherMethods,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct QuicLine {
    connections: u64,
    datagrams_sent: u64,
    datagrams_received: u64,
    bytes_sent: u64,
    bytes_received: u64,
    ack_frames_sent: u64,
    ack_frames_received: u64,
    lost_packets: u64,
    lost_bytes: u64,
}

pub(super) fn encode(usage: &TrafficUsage) -> Vec<ClientTrafficLine> {
    usage
        .clients()
        .iter()
        .map(ClientTrafficLine::from)
        .collect()
}

/// Rebuilds the tally through its own additions, which restore its bounds.
pub(super) fn decode(lines: Vec<ClientTrafficLine>) -> anyhow::Result<TrafficUsage> {
    let mut usage = TrafficUsage::default();
    for line in lines {
        let client = line.client.into_client()?;
        let client = usage.admit_client(client);
        for stream in line.streams {
            let kind = TrafficStreamKind::from_name(&stream.kind)
                .with_context(|| format!("unknown stream kind {:?}", stream.kind))?;
            usage.add_stream(
                &client,
                kind,
                TrafficBytes {
                    sent: stream.sent,
                    received: stream.received,
                },
            );
        }
        for call in line.calls {
            let route = match call.route {
                RouteLine::Grpc(path) => TrafficRoute::Grpc(GrpcMethod::try_new(&path)?),
                RouteLine::Http => TrafficRoute::Http,
                RouteLine::OtherMethods => TrafficRoute::OtherMethods,
            };
            usage.add_call(
                &client,
                route,
                CallTraffic {
                    calls: call.calls,
                    bytes: TrafficBytes {
                        sent: call.sent,
                        received: call.received,
                    },
                },
            );
        }
        if let Some(quic) = line.quic {
            usage.add_quic(&client, quic.into_traffic());
        }
        usage.add_sessions_open(&client, line.sessions_open);
    }
    Ok(usage)
}

impl From<&ClientTraffic> for ClientTrafficLine {
    fn from(traffic: &ClientTraffic) -> Self {
        let quic = traffic.quic();
        Self {
            client: match traffic.client() {
                TrafficClient::Device(device) => ClientLine::Device {
                    id: device.id.as_str().to_owned(),
                    label: device.label.as_str().to_owned(),
                },
                TrafficClient::Local => ClientLine::Local,
                TrafficClient::Address(address) => ClientLine::Address(*address),
                TrafficClient::Others => ClientLine::Others,
            },
            streams: traffic
                .streams()
                .map(|(kind, bytes)| StreamLine {
                    kind: kind.as_str().to_owned(),
                    sent: bytes.sent,
                    received: bytes.received,
                })
                .collect(),
            calls: traffic
                .routes()
                .iter()
                .map(|(route, call)| CallLine {
                    route: match route {
                        TrafficRoute::Grpc(method) => RouteLine::Grpc(method.as_str().to_owned()),
                        TrafficRoute::Http => RouteLine::Http,
                        TrafficRoute::OtherMethods => RouteLine::OtherMethods,
                    },
                    calls: call.calls,
                    sent: call.bytes.sent,
                    received: call.bytes.received,
                })
                .collect(),
            quic: (!quic.is_zero()).then_some(QuicLine {
                connections: quic.connections,
                datagrams_sent: quic.datagrams_sent,
                datagrams_received: quic.datagrams_received,
                bytes_sent: quic.bytes.sent,
                bytes_received: quic.bytes.received,
                ack_frames_sent: quic.ack_frames_sent,
                ack_frames_received: quic.ack_frames_received,
                lost_packets: quic.lost_packets,
                lost_bytes: quic.lost_bytes,
            }),
            sessions_open: traffic.sessions_open(),
        }
    }
}

impl ClientLine {
    fn into_client(self) -> anyhow::Result<TrafficClient> {
        Ok(match self {
            Self::Device { id, label } => TrafficClient::Device(AuthenticatedDevice {
                id: PairedDeviceId::parse(id)?,
                label: ConnectionLabel::parse(label)?,
            }),
            Self::Local => TrafficClient::Local,
            Self::Address(address) => TrafficClient::Address(address),
            Self::Others => TrafficClient::Others,
        })
    }
}

impl QuicLine {
    const fn into_traffic(self) -> QuicTraffic {
        QuicTraffic {
            connections: self.connections,
            datagrams_sent: self.datagrams_sent,
            datagrams_received: self.datagrams_received,
            bytes: TrafficBytes {
                sent: self.bytes_sent,
                received: self.bytes_received,
            },
            ack_frames_sent: self.ack_frames_sent,
            ack_frames_received: self.ack_frames_received,
            lost_packets: self.lost_packets,
            lost_bytes: self.lost_bytes,
        }
    }
}
