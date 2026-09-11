//! Shared gRPC and terminal WebSocket contracts.

#[cfg(feature = "grpc")]
mod grpc;

pub mod terminal;
#[cfg(feature = "grpc")]
pub mod terminal_activity;

#[allow(clippy::all, clippy::pedantic)]
#[cfg(feature = "grpc")]
pub mod pb {
    tonic::include_proto!("mimux.v1");
}

#[cfg(feature = "grpc")]
pub const FILE_DESCRIPTOR_SET: &[u8] = tonic::include_file_descriptor_set!("mimux_descriptor");

#[cfg(feature = "grpc")]
pub use grpc::{
    DecodeModelError, decode_command_palette_graph, decode_file_icon_theme,
    decode_profile_file_filter, decode_profile_keybar_configuration,
    decode_project_file_ignore_mode, decode_project_move_direction,
    decode_project_push_notifications, decode_project_update_warnings,
    decode_terminal_shell_lifecycle, encode_project_update_warnings,
};
