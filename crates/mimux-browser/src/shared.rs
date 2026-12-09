//! Domain-free presentation and browser infrastructure.

pub(crate) mod app_badge;
pub(crate) mod app_shell;
pub(crate) mod browser_storage;
pub(crate) mod client_events;
pub(crate) mod clipboard;
pub(crate) mod deadline;
pub(crate) mod device_time;
pub(crate) mod error;
pub(crate) mod field_errors;
pub(crate) mod file;
pub(crate) mod foreground;
pub(crate) mod grpc;
pub(crate) mod haptic_feedback;
pub(crate) mod panic_notice;
pub(crate) mod sequence;
pub(crate) mod snapshot_store;
pub(crate) mod text_presentation;
pub(crate) mod theme;
pub(crate) mod toast;
pub(crate) mod ui;
pub(crate) mod unsaved_changes;
pub(crate) mod view_transition;
pub(crate) mod wall_clock;
pub(crate) mod window_lock;
pub(crate) mod wire_contract;
pub(crate) mod zoom;

pub(crate) mod keyboard_viewport;

pub(crate) mod streaming;
pub(crate) mod web_transport;
