//! Application feature slices own commands, queries, decisions, and transaction
//! boundaries. Database stores encapsulate project persistence; unmigrated slices
//! retain checked SQL. The process root composes concrete capabilities.

pub mod agents;
pub mod android_app;
pub mod apps;
pub mod build_delivery;
pub mod claude_usage;
pub mod connections;
mod database;
pub mod files;
pub mod ghostty;
pub mod phone_card;
pub mod ports;
pub mod profile_terminal_tabs;
pub mod profiles;
pub mod projects;
pub mod push_notifications;
pub mod resource_monitors;
pub mod system_settings;
pub mod task_tracker;
pub mod terminal;
pub mod terminal_actions;

pub mod terminal_controls;
pub mod terminal_layouts;
pub mod wake_on_lan;
pub mod workspace;
