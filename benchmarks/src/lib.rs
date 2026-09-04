//! Shared benchmark catalogue for Criterion targets, browser measurements, and automation.

use clap::{ValueEnum, builder::PossibleValue};

#[doc(hidden)]
pub mod custom_report;
#[doc(hidden)]
pub mod linux_process;
#[doc(hidden)]
pub mod statistics;

pub const PACKAGE_NAME: &str = "mimux-benchmarks";

const TERMINAL_BRIDGE_FAST_CASES: &[BenchmarkCase] = &[BenchmarkCase::BridgePtyOutput4k];
const TERMINAL_TRANSPORT_FAST_CASES: &[BenchmarkCase] = &[BenchmarkCase::TransportReconnectCycle];
const TERMINAL_WIRE_FAST_CASES: &[BenchmarkCase] = &[BenchmarkCase::WireProtobufDecode64k];
const TERMINAL_XTERM_FAST_CASES: &[BenchmarkCase] = &[BenchmarkCase::XtermWrite4k];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Benchmark {
    Bridge,
    Transport,
    Wire,
    Xterm,
}

impl Benchmark {
    const ALL: [Self; 4] = [Self::Bridge, Self::Transport, Self::Wire, Self::Xterm];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bridge => "terminal-bridge",
            Self::Transport => "terminal-transport",
            Self::Wire => "terminal-wire",
            Self::Xterm => "terminal-xterm",
        }
    }

    #[must_use]
    pub const fn cargo_target(self) -> Option<&'static str> {
        match self {
            Self::Bridge => Some("terminal_bridge"),
            Self::Transport => Some("terminal_transport"),
            Self::Wire => Some("terminal_wire"),
            Self::Xterm => None,
        }
    }

    #[must_use]
    pub const fn sample_size(self) -> usize {
        match self {
            Self::Bridge | Self::Transport | Self::Wire => 100,
            Self::Xterm => 3,
        }
    }

    #[must_use]
    pub const fn fast_cases(self) -> &'static [BenchmarkCase] {
        match self {
            Self::Bridge => TERMINAL_BRIDGE_FAST_CASES,
            Self::Transport => TERMINAL_TRANSPORT_FAST_CASES,
            Self::Wire => TERMINAL_WIRE_FAST_CASES,
            Self::Xterm => TERMINAL_XTERM_FAST_CASES,
        }
    }
}

impl std::fmt::Display for Benchmark {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl ValueEnum for Benchmark {
    fn value_variants<'variants>() -> &'variants [Self] {
        &Self::ALL
    }

    fn to_possible_value(&self) -> Option<PossibleValue> {
        Some(PossibleValue::new(self.as_str()))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BenchmarkCase {
    BridgePtyOutput4k,
    BridgePtyOutput32x4k,
    TransportReconnectCycle,
    TransportHeartbeatCycle,
    WireHeartbeat,
    WireSessionNotFound,
    WireRawEncode1b,
    WireProtobufEncode1b,
    WireRawDecode1b,
    WireProtobufDecode1b,
    WireRawEncode64b,
    WireProtobufEncode64b,
    WireRawDecode64b,
    WireProtobufDecode64b,
    WireRawEncode8k,
    WireProtobufEncode8k,
    WireRawDecode8k,
    WireProtobufDecode8k,
    WireRawEncode64k,
    WireProtobufEncode64k,
    WireRawDecode64k,
    WireProtobufDecode64k,
    WireClientHelloEncode,
    WireClientHelloDecode,
    WireClientResizeEncode,
    WireClientResizeDecode,
    WireClientHeartbeatAckEncode,
    WireClientHeartbeatAckDecode,
    WireServerHelloEncode,
    WireServerHelloDecode,
    WireServerHeartbeatEncode,
    WireServerHeartbeatDecode,
    WireServerRejectedEncode,
    WireServerRejectedDecode,
    WireServerEndedEncode,
    WireServerEndedDecode,
    WireRawClientResizeEncode,
    WireRawClientResizeDecode,
    WireRawClientHeartbeatAckEncode,
    WireRawClientHeartbeatAckDecode,
    WireRawServerHeartbeatEncode,
    WireRawServerHeartbeatDecode,
    WireRawServerRejectedEncode,
    WireRawServerRejectedDecode,
    WireRawServerEndedEncode,
    WireRawServerEndedDecode,
    XtermWrite4k,
    XtermWrite64k,
}

impl BenchmarkCase {
    const ALL: [Self; 48] = [
        Self::BridgePtyOutput4k,
        Self::BridgePtyOutput32x4k,
        Self::TransportReconnectCycle,
        Self::TransportHeartbeatCycle,
        Self::WireHeartbeat,
        Self::WireSessionNotFound,
        Self::WireRawEncode1b,
        Self::WireProtobufEncode1b,
        Self::WireRawDecode1b,
        Self::WireProtobufDecode1b,
        Self::WireRawEncode64b,
        Self::WireProtobufEncode64b,
        Self::WireRawDecode64b,
        Self::WireProtobufDecode64b,
        Self::WireRawEncode8k,
        Self::WireProtobufEncode8k,
        Self::WireRawDecode8k,
        Self::WireProtobufDecode8k,
        Self::WireRawEncode64k,
        Self::WireProtobufEncode64k,
        Self::WireRawDecode64k,
        Self::WireProtobufDecode64k,
        Self::WireClientHelloEncode,
        Self::WireClientHelloDecode,
        Self::WireClientResizeEncode,
        Self::WireClientResizeDecode,
        Self::WireClientHeartbeatAckEncode,
        Self::WireClientHeartbeatAckDecode,
        Self::WireServerHelloEncode,
        Self::WireServerHelloDecode,
        Self::WireServerHeartbeatEncode,
        Self::WireServerHeartbeatDecode,
        Self::WireServerRejectedEncode,
        Self::WireServerRejectedDecode,
        Self::WireServerEndedEncode,
        Self::WireServerEndedDecode,
        Self::WireRawClientResizeEncode,
        Self::WireRawClientResizeDecode,
        Self::WireRawClientHeartbeatAckEncode,
        Self::WireRawClientHeartbeatAckDecode,
        Self::WireRawServerHeartbeatEncode,
        Self::WireRawServerHeartbeatDecode,
        Self::WireRawServerRejectedEncode,
        Self::WireRawServerRejectedDecode,
        Self::WireRawServerEndedEncode,
        Self::WireRawServerEndedDecode,
        Self::XtermWrite4k,
        Self::XtermWrite64k,
    ];

    #[must_use]
    pub const fn all() -> &'static [Self] {
        &Self::ALL
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BridgePtyOutput4k => "pty-output/4k",
            Self::BridgePtyOutput32x4k => "pty-output/32x4k",
            Self::TransportReconnectCycle => "reconnect-cycle",
            Self::TransportHeartbeatCycle => "heartbeat-cycle",
            Self::WireHeartbeat => "heartbeat",
            Self::WireSessionNotFound => "rejection/session-not-found",
            Self::WireRawEncode1b => "raw/encode/1b",
            Self::WireProtobufEncode1b => "protobuf/encode/1b",
            Self::WireRawDecode1b => "raw/decode/1b",
            Self::WireProtobufDecode1b => "protobuf/decode/1b",
            Self::WireRawEncode64b => "raw/encode/64b",
            Self::WireProtobufEncode64b => "protobuf/encode/64b",
            Self::WireRawDecode64b => "raw/decode/64b",
            Self::WireProtobufDecode64b => "protobuf/decode/64b",
            Self::WireRawEncode8k => "raw/encode/8k",
            Self::WireProtobufEncode8k => "protobuf/encode/8k",
            Self::WireRawDecode8k => "raw/decode/8k",
            Self::WireProtobufDecode8k => "protobuf/decode/8k",
            Self::WireRawEncode64k => "raw/encode/64k",
            Self::WireProtobufEncode64k => "protobuf/encode/64k",
            Self::WireRawDecode64k => "raw/decode/64k",
            Self::WireProtobufDecode64k => "protobuf/decode/64k",
            Self::WireClientHelloEncode => "protobuf/client/encode/hello",
            Self::WireClientHelloDecode => "protobuf/client/decode/hello",
            Self::WireClientResizeEncode => "protobuf/client/encode/resize",
            Self::WireClientResizeDecode => "protobuf/client/decode/resize",
            Self::WireClientHeartbeatAckEncode => "protobuf/client/encode/heartbeat-ack",
            Self::WireClientHeartbeatAckDecode => "protobuf/client/decode/heartbeat-ack",
            Self::WireServerHelloEncode => "protobuf/server/encode/hello",
            Self::WireServerHelloDecode => "protobuf/server/decode/hello",
            Self::WireServerHeartbeatEncode => "protobuf/server/encode/heartbeat",
            Self::WireServerHeartbeatDecode => "protobuf/server/decode/heartbeat",
            Self::WireServerRejectedEncode => "protobuf/server/encode/rejected",
            Self::WireServerRejectedDecode => "protobuf/server/decode/rejected",
            Self::WireServerEndedEncode => "protobuf/server/encode/ended",
            Self::WireServerEndedDecode => "protobuf/server/decode/ended",
            Self::WireRawClientResizeEncode => "raw/client/encode/resize",
            Self::WireRawClientResizeDecode => "raw/client/decode/resize",
            Self::WireRawClientHeartbeatAckEncode => "raw/client/encode/heartbeat-ack",
            Self::WireRawClientHeartbeatAckDecode => "raw/client/decode/heartbeat-ack",
            Self::WireRawServerHeartbeatEncode => "raw/server/encode/heartbeat",
            Self::WireRawServerHeartbeatDecode => "raw/server/decode/heartbeat",
            Self::WireRawServerRejectedEncode => "raw/server/encode/rejected",
            Self::WireRawServerRejectedDecode => "raw/server/decode/rejected",
            Self::WireRawServerEndedEncode => "raw/server/encode/ended",
            Self::WireRawServerEndedDecode => "raw/server/decode/ended",
            Self::XtermWrite4k => "write/4k",
            Self::XtermWrite64k => "write/64k",
        }
    }

    #[must_use]
    pub const fn benchmark(self) -> Benchmark {
        match self {
            Self::BridgePtyOutput4k | Self::BridgePtyOutput32x4k => Benchmark::Bridge,
            Self::TransportReconnectCycle | Self::TransportHeartbeatCycle => Benchmark::Transport,
            Self::WireHeartbeat
            | Self::WireSessionNotFound
            | Self::WireRawEncode1b
            | Self::WireProtobufEncode1b
            | Self::WireRawDecode1b
            | Self::WireProtobufDecode1b
            | Self::WireRawEncode64b
            | Self::WireProtobufEncode64b
            | Self::WireRawDecode64b
            | Self::WireProtobufDecode64b
            | Self::WireRawEncode8k
            | Self::WireProtobufEncode8k
            | Self::WireRawDecode8k
            | Self::WireProtobufDecode8k
            | Self::WireRawEncode64k
            | Self::WireProtobufEncode64k
            | Self::WireRawDecode64k
            | Self::WireProtobufDecode64k
            | Self::WireClientHelloEncode
            | Self::WireClientHelloDecode
            | Self::WireClientResizeEncode
            | Self::WireClientResizeDecode
            | Self::WireClientHeartbeatAckEncode
            | Self::WireClientHeartbeatAckDecode
            | Self::WireServerHelloEncode
            | Self::WireServerHelloDecode
            | Self::WireServerHeartbeatEncode
            | Self::WireServerHeartbeatDecode
            | Self::WireServerRejectedEncode
            | Self::WireServerRejectedDecode
            | Self::WireServerEndedEncode
            | Self::WireServerEndedDecode
            | Self::WireRawClientResizeEncode
            | Self::WireRawClientResizeDecode
            | Self::WireRawClientHeartbeatAckEncode
            | Self::WireRawClientHeartbeatAckDecode
            | Self::WireRawServerHeartbeatEncode
            | Self::WireRawServerHeartbeatDecode
            | Self::WireRawServerRejectedEncode
            | Self::WireRawServerRejectedDecode
            | Self::WireRawServerEndedEncode
            | Self::WireRawServerEndedDecode => Benchmark::Wire,
            Self::XtermWrite4k | Self::XtermWrite64k => Benchmark::Xterm,
        }
    }
}

impl std::fmt::Display for BenchmarkCase {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl ValueEnum for BenchmarkCase {
    fn value_variants<'variants>() -> &'variants [Self] {
        &Self::ALL
    }

    fn to_possible_value(&self) -> Option<PossibleValue> {
        Some(PossibleValue::new(self.as_str()))
    }
}
