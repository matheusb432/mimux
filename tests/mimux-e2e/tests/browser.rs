#![cfg(test)]

//! Long browser journeys through the served Mimux application.
//!
//! Each journey completes a distinct user goal through semantic UI behavior.
//! Browser-independent decisions and transport details remain in host or server tests.

#[path = "browser/support.rs"]
mod support;

#[path = "browser/command_palette_journey.rs"]
mod command_palette_journey;
#[path = "browser/file_sort_journey.rs"]
mod file_sort_journey;
#[path = "browser/files_journey.rs"]
mod files_journey;
#[path = "browser/keybar_journey.rs"]
mod keybar_journey;
#[path = "browser/profile_journey.rs"]
mod profile_journey;
#[path = "browser/project_management_journey.rs"]
mod project_management_journey;
#[path = "browser/pwa_journey.rs"]
mod pwa_journey;
#[path = "browser/settings_detail_routes_journey.rs"]
mod settings_detail_routes_journey;
#[path = "browser/shared_actions_journey.rs"]
mod shared_actions_journey;
#[path = "browser/system_settings_journey.rs"]
mod system_settings_journey;
#[path = "browser/terminal_input_journey.rs"]
mod terminal_input_journey;
#[path = "browser/terminal_journey.rs"]
mod terminal_journey;
#[path = "browser/terminal_quick_read_journey.rs"]
mod terminal_quick_read_journey;
#[path = "browser/terminal_to_files_journey.rs"]
mod terminal_to_files_journey;
#[path = "browser/viewport_layout.rs"]
mod viewport_layout;

#[path = "browser/quick_upload_journey.rs"]
mod quick_upload_journey;

#[path = "browser/connections_journey.rs"]
mod connections_journey;
