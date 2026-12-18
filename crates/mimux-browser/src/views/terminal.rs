//! Terminal picker, session UI, state, and browser runtime.

pub(crate) mod api;
pub(crate) mod available_terminal_sessions;
mod close_session_tab;
pub(crate) mod cmd_pallete;
mod home_add_project;
mod home_membership;
mod home_projects;
mod home_tour;
pub(crate) mod host_away_landing;
mod missing_session_creation;
mod other_sessions_tour;
pub(crate) mod profile_terminal_tabs;
pub(crate) mod terminal_actions;
pub(crate) mod terminal_actions_view;
pub(crate) mod terminal_activity;
mod terminal_grid;
pub(crate) mod terminal_model;
mod terminal_navigation;
pub(crate) mod terminal_picker_view;
pub(crate) mod terminal_rail;
mod terminal_rail_gesture;
mod terminal_runtime;
mod terminal_session_renderer_host;
mod terminal_session_state;
pub(crate) mod terminal_settings;
mod terminal_settings_tour;
pub(crate) mod terminal_settings_view;
pub(crate) mod terminal_state;
pub(crate) mod terminal_view;
pub(crate) mod ui;
mod workspace_tour;

pub(crate) mod terminal_layouts;

pub(crate) mod terminal_controls;
