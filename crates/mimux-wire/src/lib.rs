//! Shared HTTP, gRPC, WebTransport, and local desktop contracts.

pub mod agents;
pub mod android_app;
pub mod apps;
pub mod ask;
pub mod claude_usage;
pub mod client_event_fields;
pub mod desktop_entry;
pub mod device_lock;
pub mod feed_fingerprint;
pub mod file_preview;
pub mod first_run;
pub mod ghostty;
pub mod phone_computer_list;
pub mod phone_relay;
pub mod quake;
pub mod server_doctor;
pub mod session_window;

#[cfg(feature = "grpc")]
pub mod feed_frames;
#[cfg(feature = "grpc")]
mod grpc;
#[cfg(feature = "grpc")]
pub mod host_forward;
#[cfg(feature = "grpc")]
pub mod host_power;
#[cfg(feature = "grpc")]
pub mod host_wake;
#[cfg(feature = "grpc")]
pub mod sleep_hold;

#[cfg(feature = "grpc")]
mod stream_deflate;
#[cfg(feature = "framing")]
pub mod streaming;
pub mod task_picker;
pub mod terminal;
#[cfg(feature = "grpc")]
pub mod terminal_activity;
pub mod usage_display;
pub mod workspace;

#[allow(clippy::all, clippy::pedantic)]
#[cfg(feature = "grpc")]
pub mod pb {
    tonic::include_proto!("mimux.v1");
}

#[cfg(feature = "grpc")]
pub const FILE_DESCRIPTOR_SET: &[u8] = tonic::include_file_descriptor_set!("mimux_descriptor");

/// Fingerprint of the protobuf definitions. A client and server with different fingerprints may
/// misread each other's messages.
#[cfg(feature = "grpc")]
pub const WIRE_CONTRACT: &str = include!(concat!(env!("OUT_DIR"), "/wire_contract.rs"));

#[cfg(feature = "grpc")]
pub use grpc::client_events;
#[cfg(feature = "grpc")]
pub use grpc::{
    DecodeModelError, DecodeSyntaxHighlightError, DecodeWorkspaceRecordError, PROFILE_NAME_PATH,
    PROFILE_PROJECTS_PATH, decode_command_palette_graph, decode_desk_presence,
    decode_file_icon_theme, decode_host_session, decode_profile_file_filter,
    decode_project_affiliation, decode_project_move_direction, decode_project_terminal_tab_title,
    decode_project_update_warnings, decode_syntax_highlight,
    decode_terminal_control_opacity_behavior, decode_terminal_keybar_configuration,
    decode_terminal_shell_lifecycle, decode_terminal_tab_title_mode, decode_workspace_record,
    decode_workspace_record_value, decode_workspace_records, encode_project_update_warnings,
    encode_workspace_record, encode_workspace_record_value, presence_response,
    workspace_records_responses,
};
#[cfg(feature = "grpc")]
pub use stream_deflate::DeflateStreamError;

pub mod pet;
