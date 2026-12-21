//! Native Linux terminal application for Mimux: the parts that run without a display.
#![cfg(target_os = "linux")]

pub mod appearance_choices;
pub mod appearance_panel;
pub mod appearance_texture;
pub mod ask;
pub mod atomic_write;
pub mod catalog_editor_keys;
pub mod configuration_directory;
mod controller;
pub mod custom_shaders;
pub mod desktop;
pub mod desktop_clock;
pub mod file_preview;
pub mod file_viewer;
pub mod folder_tree;
pub mod gdk_environment;
pub mod ghostty_sources;
pub mod git_viewer;
pub mod headless_gl;
pub mod key_classes;
pub mod keybindings;
pub mod link_opener;
pub mod pane_folder;
pub mod path_hover;
pub mod port_directory;
pub mod port_state_file;
pub mod quake;
pub mod remote_file_copies;
pub mod sentence;
pub mod server_access;
pub mod server_link;
pub mod session_files;
pub mod session_window_state;
pub mod shell_bus;
pub mod summon_context;
pub mod tab_terminal;
pub mod task_picker_keys;
pub mod task_picker_state;
pub mod terminal_cells;
#[cfg(test)]
mod test_fixtures;
pub mod window_capabilities;
pub mod window_shell;
