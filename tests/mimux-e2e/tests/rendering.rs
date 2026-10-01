//! Browser contracts for the production renderer and phone layout.
//! These tests enter a seeded surface directly and inspect its rendering contract.

#[path = "rendering/terminal_activity.rs"]
mod terminal_activity;
#[path = "rendering/terminal_controls.rs"]
mod terminal_controls;
#[path = "rendering/terminal_renderer.rs"]
mod terminal_renderer;
#[path = "rendering/viewport_layout.rs"]
mod viewport_layout;

#[path = "rendering/file_preview.rs"]
mod file_preview;

#[path = "rendering/files_header.rs"]
mod files_header;

#[path = "rendering/xterm.rs"]
mod xterm;

#[path = "rendering/profile_projects.rs"]
mod profile_projects;

#[path = "rendering/terminal_drawer.rs"]
mod terminal_drawer;

#[path = "rendering/workspace_swipes.rs"]
mod workspace_swipes;

#[path = "rendering/form_saves.rs"]
mod form_saves;

#[path = "rendering/guided_tour.rs"]
mod guided_tour;
