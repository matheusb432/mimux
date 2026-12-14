//! One integration test binary, so a dependency change links it once instead of once per file.

mod agent_threads;
mod agent_transcripts;
mod android_app_releases;
mod database;
#[cfg(target_os = "linux")]
mod desktop_idle_suspend;
mod directory_listing;
#[cfg(target_os = "linux")]
mod logind_power_events;
#[cfg(target_os = "linux")]
mod logind_sleep_inhibitor;
mod project_tool_tabs;
mod replica_upgrade;
mod snapshot;
mod tool_launchers;
mod tool_layout_seed;
mod wake_relay_certificates;
mod workspace_apply;
mod workspace_backup;
mod workspace_capture;
mod workspace_records;
mod workspace_store;
