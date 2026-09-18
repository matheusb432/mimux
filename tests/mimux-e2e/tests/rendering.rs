//! Browser contracts for the production renderer and phone layout.
//! These tests enter a seeded surface directly and inspect its rendering contract.

#[path = "rendering/terminal_controls.rs"]
mod terminal_controls;
#[path = "rendering/terminal_renderer.rs"]
mod terminal_renderer;
#[path = "rendering/viewport_layout.rs"]
mod viewport_layout;

#[path = "rendering/file_preview.rs"]
mod file_preview;

#[path = "rendering/xterm.rs"]
mod xterm;
