//! Native Linux terminal application for Mimux: the parts that run without a display.
#![cfg(target_os = "linux")]

pub mod custom_shaders;
pub mod desktop;
pub mod keybindings;
pub mod port_directory;
pub mod quake;
pub mod server_access;
pub mod tab_terminal;
pub mod terminal_cells;
pub mod window_shell;
