pub mod input;
pub mod pane_listing;
pub mod quick_read;

#[cfg(feature = "grpc")]
mod protobuf;

#[cfg(feature = "grpc")]
mod compression;

#[cfg(feature = "grpc")]
pub use compression::{
    EncodedTerminalFrame, TerminalServerFrameDecoder, TerminalServerFrameEncoder,
};
#[cfg(feature = "grpc")]
pub use protobuf::{
    AttachedTerminal, DecodeTerminalFrameError, SessionCompanion, TERMINAL_DATA_BYTES_MAX,
    TerminalClientFrame, TerminalData, TerminalDataError, TerminalDimensions,
    TerminalDimensionsError, TerminalHello, TerminalOutputCadence, TerminalRecentFilesUpdate,
    TerminalReconnectPolicy, TerminalRejection, TerminalServerFrame, TerminalStreamState,
    TerminalTarget, TerminalView, TerminalVisibility, decode_terminal_client_frame,
    decode_terminal_hello, decode_terminal_server_frame, encode_terminal_client_frame,
    encode_terminal_hello, encode_terminal_server_frame, recent_files_fingerprint,
};
