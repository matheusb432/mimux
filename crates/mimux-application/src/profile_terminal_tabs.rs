//! Persistent terminal-tab intent scoped to profiles. Stored tabs name the machine that runs their
//! session, this machine's included; operations take this machine's name and speak of its tabs
//! with no host, as the API does.

pub mod adopt_local_machine_name;
pub mod close_profile_terminal_tabs;
pub mod get_profile_terminal_tabs;
pub mod open_profile_terminal_tab;
mod persistence;
pub mod project_terminal_tab_store;
pub mod reorder_project_terminal_tabs;
