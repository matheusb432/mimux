//! Application feature slices own commands, queries, decisions, checked SQL,
//! and transaction boundaries. Concrete capabilities are composed by the
//! process root.

pub mod cmd_palette_actions;
pub mod connections;
mod database;
pub mod files;
pub mod ports;
pub mod profile_terminal_tabs;
pub mod profiles;
pub mod projects;
pub mod push_notifications;
pub mod system_settings;
pub mod terminal;
