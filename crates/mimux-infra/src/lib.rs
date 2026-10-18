//! Infrastructure adapters for the application database, external processes,
//! PTYs, and the local filesystem.

pub mod autostart;
mod child_process_log;
pub mod connections;
pub mod db;
pub mod fs;
#[cfg(all(feature = "ghostty", target_os = "linux"))]
pub mod ghostty;
pub mod hermetic;
pub mod multiplexer;
pub mod pty;
pub mod remote_hosts;
pub mod shell;
pub mod snapshot;
pub mod ssh;
pub mod tmux;
pub mod web_push;
pub mod zellij;

pub mod app_db;
pub mod profile_terminal_tabs;
pub mod profiles;
pub mod projects;
pub mod terminal_layouts;
