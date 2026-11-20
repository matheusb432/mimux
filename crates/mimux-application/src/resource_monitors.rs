//! Resource monitors: recordings of what the tmux server, its sessions, mimux, and the system use,
//! and what the server exchanges with its clients, which the server samples on a schedule and
//! keeps in files, and the reports and instant snapshots computed from them.
//! `docs/agents/backend.md` owns the contract.

pub mod get_resource_monitor;
pub mod get_resource_monitor_report;
pub mod get_resource_snapshot;
pub mod list_resource_monitors;
pub mod record_resource_sample;
pub mod resource_monitor_store;
pub mod resume_resource_monitors;
pub mod start_resource_monitor;
pub mod stop_resource_monitor;

#[cfg(test)]
pub(crate) mod fakes;
