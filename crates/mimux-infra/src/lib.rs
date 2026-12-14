//! Infrastructure adapters for the application database, external processes,
//! PTYs, and the local filesystem.

pub mod agent_processes;
pub mod agent_transcripts;
pub mod agent_turn_questions;
pub mod android_app_releases;
pub mod apps;
pub mod autostart;
pub mod build_delivery;
mod child_process_log;
pub mod claude_usage;
pub mod connections;
pub mod db;
#[cfg(target_os = "linux")]
pub mod desktop_idle_suspend;
pub mod fs;
pub mod herdr_core;
pub mod hermetic;
pub mod lan_probe;
pub mod local_networks;
#[cfg(target_os = "linux")]
pub mod logind_power_events;
#[cfg(target_os = "linux")]
mod logind_seat;
#[cfg(target_os = "linux")]
pub mod logind_sleep_inhibitor;
pub mod multiplexer;
#[cfg(target_os = "linux")]
mod process_stat;
pub mod pty;
pub mod pushward;
pub mod remote_host_home_addresses;
pub mod remote_hosts;
pub mod resource_monitors;
mod retry_after;
pub mod shell;
pub mod snapshot;
pub mod ssh;
pub mod tailnet_peers;
pub mod tmux;
pub mod usage_display;
pub mod web_push;

pub mod agent_threads;
pub mod app_db;
pub mod profile_terminal_tabs;
pub mod profiles;
pub mod projects;
pub mod terminal_layouts;
pub mod workspace;
