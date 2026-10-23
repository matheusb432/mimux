pub mod input;
pub mod quick_read;

#[cfg(feature = "grpc")]
mod protobuf;

#[cfg(feature = "grpc")]
mod compression;

#[cfg(feature = "grpc")]
pub use compression::{EncodedTerminalOutput, encode_terminal_output};
#[cfg(feature = "grpc")]
pub use protobuf::{
    DecodeTerminalFrameError, TERMINAL_DATA_BYTES_MAX, TerminalBandwidthMode, TerminalClientFrame,
    TerminalData, TerminalDataError, TerminalDimensions, TerminalDimensionsError, TerminalHello,
    TerminalReconnectPolicy, TerminalRejection, TerminalServerFrame, TerminalStreamState,
    TerminalTarget, TerminalVisibility, decode_terminal_client_frame, decode_terminal_hello,
    decode_terminal_server_frame, decode_terminal_server_frame_with_mode,
    encode_terminal_client_frame, encode_terminal_hello, encode_terminal_server_frame,
};
