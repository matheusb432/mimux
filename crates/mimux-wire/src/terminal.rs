#[cfg(feature = "grpc")]
mod protobuf;

#[cfg(feature = "grpc")]
pub use protobuf::{
    DecodeTerminalFrameError, TERMINAL_DATA_BYTES_MAX, TerminalClientFrame, TerminalData,
    TerminalDataError, TerminalDimensions, TerminalDimensionsError, TerminalHello,
    TerminalReconnectPolicy, TerminalRejection, TerminalServerFrame, TerminalStreamState,
    TerminalTarget, decode_terminal_client_frame, decode_terminal_hello,
    decode_terminal_server_frame, encode_terminal_client_frame, encode_terminal_hello,
    encode_terminal_server_frame,
};
