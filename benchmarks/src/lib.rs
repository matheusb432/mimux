//! Shared benchmark catalogue for Criterion targets and browser measurements.

#[doc(hidden)]
pub mod budget;
#[doc(hidden)]
pub mod comparison;
#[doc(hidden)]
pub mod custom_report;
#[doc(hidden)]
pub mod linux_process;
#[doc(hidden)]
pub mod progress;
#[doc(hidden)]
pub mod report_options;
#[doc(hidden)]
pub mod statistics;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Benchmark {
    Transport,
    Wire,
    Xterm,
}

impl Benchmark {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Transport => "terminal-transport",
            Self::Wire => "terminal-wire",
            Self::Xterm => "terminal-xterm",
        }
    }

    #[must_use]
    pub const fn sample_size(self) -> usize {
        match self {
            Self::Transport | Self::Wire => 100,
            Self::Xterm => 3,
        }
    }
}

impl std::fmt::Display for Benchmark {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BenchmarkCase {
    TransportReconnectCycle,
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
    WireOutputRedraw64b,
    WireOutputCompressed8k,
    WireOutputCompressed64k,
    WireOutputIncompressible64k,
    WireClientHelloEncode,
    WireClientHelloDecode,
    WireClientResizeEncode,
    WireClientResizeDecode,
    WireServerHelloEncode,
    WireServerHelloDecode,
    WireServerRejectedEncode,
    WireServerRejectedDecode,
    WireServerEndedEncode,
    WireServerEndedDecode,
    WireRawClientResizeEncode,
    WireRawClientResizeDecode,
    WireRawServerRejectedEncode,
    WireRawServerRejectedDecode,
    WireRawServerEndedEncode,
    WireRawServerEndedDecode,
    XtermWrite4k,
    XtermWrite64k,
}

impl BenchmarkCase {
    const ALL: [Self; 40] = [
        Self::TransportReconnectCycle,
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
        Self::WireOutputRedraw64b,
        Self::WireOutputCompressed8k,
        Self::WireOutputCompressed64k,
        Self::WireOutputIncompressible64k,
        Self::WireClientHelloEncode,
        Self::WireClientHelloDecode,
        Self::WireClientResizeEncode,
        Self::WireClientResizeDecode,
        Self::WireServerHelloEncode,
        Self::WireServerHelloDecode,
        Self::WireServerRejectedEncode,
        Self::WireServerRejectedDecode,
        Self::WireServerEndedEncode,
        Self::WireServerEndedDecode,
        Self::WireRawClientResizeEncode,
        Self::WireRawClientResizeDecode,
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
            Self::TransportReconnectCycle => "reconnect-cycle",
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
            Self::WireOutputRedraw64b => "protobuf/output/stream/redraw-64b",
            Self::WireOutputCompressed8k => "protobuf/output/stream/8k",
            Self::WireOutputCompressed64k => "protobuf/output/stream/64k",
            Self::WireOutputIncompressible64k => "protobuf/output/stream/incompressible-64k",
            Self::WireClientHelloEncode => "protobuf/client/encode/hello",
            Self::WireClientHelloDecode => "protobuf/client/decode/hello",
            Self::WireClientResizeEncode => "protobuf/client/encode/resize",
            Self::WireClientResizeDecode => "protobuf/client/decode/resize",
            Self::WireServerHelloEncode => "protobuf/server/encode/hello",
            Self::WireServerHelloDecode => "protobuf/server/decode/hello",
            Self::WireServerRejectedEncode => "protobuf/server/encode/rejected",
            Self::WireServerRejectedDecode => "protobuf/server/decode/rejected",
            Self::WireServerEndedEncode => "protobuf/server/encode/ended",
            Self::WireServerEndedDecode => "protobuf/server/decode/ended",
            Self::WireRawClientResizeEncode => "raw/client/encode/resize",
            Self::WireRawClientResizeDecode => "raw/client/decode/resize",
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
            Self::TransportReconnectCycle => Benchmark::Transport,
            Self::WireSessionNotFound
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
            | Self::WireOutputRedraw64b
            | Self::WireOutputCompressed8k
            | Self::WireOutputCompressed64k
            | Self::WireOutputIncompressible64k
            | Self::WireClientHelloEncode
            | Self::WireClientHelloDecode
            | Self::WireClientResizeEncode
            | Self::WireClientResizeDecode
            | Self::WireServerHelloEncode
            | Self::WireServerHelloDecode
            | Self::WireServerRejectedEncode
            | Self::WireServerRejectedDecode
            | Self::WireServerEndedEncode
            | Self::WireServerEndedDecode
            | Self::WireRawClientResizeEncode
            | Self::WireRawClientResizeDecode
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
