#![cfg(target_os = "linux")]

//! One integration test binary, so a dependency change links it once instead of once per file.

mod agents;
mod app_items;
mod appearance;
mod appearance_traffic;
mod ask;
mod catalog_changes;
mod catalog_editor;
mod desktop;
mod file_preview;
mod frame_rig;
mod git_window;
mod https_proxy;
mod palette;
mod quake;
mod quake_dock;
mod support;
mod tab_order;
mod tab_terminal;
mod task_picker;
mod uploads;
