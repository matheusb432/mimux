//! Shared benchmark catalogue for Criterion targets, browser measurements, and automation.

use clap::{ValueEnum, builder::PossibleValue};

pub const PACKAGE_NAME: &str = "mimux-benchmarks";

const TERMINAL_BRIDGE_FAST_CASES: &[BenchmarkCase] = &[BenchmarkCase::BridgePtyOutput4k];
const TERMINAL_TRANSPORT_FAST_CASES: &[BenchmarkCase] = &[BenchmarkCase::TransportReconnectCycle];
const TERMINAL_WIRE_FAST_CASES: &[BenchmarkCase] = &[BenchmarkCase::WireSessionNotFound];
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

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bridge => "terminal-bridge",
            Self::Transport => "terminal-transport",
            Self::Wire => "terminal-wire",
            Self::Xterm => "terminal-xterm",
        }
    }

    pub const fn cargo_target(self) -> Option<&'static str> {
        match self {
            Self::Bridge => Some("terminal_bridge"),
            Self::Transport => Some("terminal_transport"),
            Self::Wire => Some("terminal_wire"),
            Self::Xterm => None,
        }
    }

    pub const fn sample_size(self) -> usize {
        match self {
            Self::Bridge | Self::Transport | Self::Wire => 100,
            Self::Xterm => 3,
        }
    }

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
    XtermWrite4k,
    XtermWrite64k,
}

impl BenchmarkCase {
    const ALL: [Self; 8] = [
        Self::BridgePtyOutput4k,
        Self::BridgePtyOutput32x4k,
        Self::TransportReconnectCycle,
        Self::TransportHeartbeatCycle,
        Self::WireHeartbeat,
        Self::WireSessionNotFound,
        Self::XtermWrite4k,
        Self::XtermWrite64k,
    ];

    pub const fn all() -> &'static [Self] {
        &Self::ALL
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BridgePtyOutput4k => "pty-output/4k",
            Self::BridgePtyOutput32x4k => "pty-output/32x4k",
            Self::TransportReconnectCycle => "reconnect-cycle",
            Self::TransportHeartbeatCycle => "heartbeat-cycle",
            Self::WireHeartbeat => "heartbeat",
            Self::WireSessionNotFound => "rejection/session-not-found",
            Self::XtermWrite4k => "write/4k",
            Self::XtermWrite64k => "write/64k",
        }
    }

    pub const fn benchmark(self) -> Benchmark {
        match self {
            Self::BridgePtyOutput4k | Self::BridgePtyOutput32x4k => Benchmark::Bridge,
            Self::TransportReconnectCycle | Self::TransportHeartbeatCycle => Benchmark::Transport,
            Self::WireHeartbeat | Self::WireSessionNotFound => Benchmark::Wire,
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
