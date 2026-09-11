#[cfg(feature = "grpc")]
mod protobuf;

#[cfg(feature = "grpc")]
pub use protobuf::{
    DecodeTerminalFrameError, TERMINAL_DATA_BYTES_MAX, TerminalClientFrame, TerminalData,
    TerminalDataError, TerminalDimensions, TerminalDimensionsError, TerminalReconnectPolicy,
    TerminalRejection, TerminalServerFrame, TerminalStreamState, TerminalTarget,
    decode_terminal_client_frame, decode_terminal_server_frame, encode_terminal_client_frame,
    encode_terminal_server_frame,
};

pub const HEARTBEAT_PERIOD_MS: u64 = 20_000;
pub const LIVENESS_TIMEOUT_MS: u64 = 45_000;
