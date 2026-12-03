//! One integration test binary, so a dependency change links it once instead of once per file.

mod agent_transcripts;
mod agents;
// Cargo requires integration tests to belong to a package; their source stays workspace-owned.
#[cfg(test)]
#[path = "../../../tests/application/mod.rs"]
mod application;
mod apps;
mod build_delivery;
mod claude_usage;
mod connection_access;
mod file_previews;
mod git_module;
mod grpc_endpoints;
mod local_socket;
mod ops_cli;
mod phone_card;
mod phone_computers;
mod process_lifecycle;
mod profile_terminal_tabs_persistence;
mod profiles_persistence;
mod projects_persistence;
mod remote_hosts;
mod resource_monitors;
mod sleeping_box;
mod support;
mod tailscale_connections;
mod task_tracker;
mod tasks_module;
mod terminal_activity;
mod terminal_endpoints;
mod upload_sessions;
mod wake;
mod workspace;
