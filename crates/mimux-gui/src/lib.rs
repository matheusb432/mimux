//! Native Linux terminal application for Mimux: the parts that run without a display.
#![cfg(target_os = "linux")]

pub mod appearance_choices;
pub mod appearance_panel;
pub mod custom_shaders;
pub mod desktop;
pub mod file_preview;
pub mod file_viewer;
pub mod folder_tree;
pub mod ghostty_sources;
pub mod keybindings;
pub mod path_hover;
pub mod port_directory;
pub mod quake;
pub mod server_access;
pub mod server_link;
pub mod session_files;
pub mod session_window_state;
pub mod tab_terminal;
pub mod terminal_cells;
pub mod window_shell;
