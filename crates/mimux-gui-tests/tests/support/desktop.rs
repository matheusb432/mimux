//! A desktop, quake, or Ask task and a headless window shell against a real server whose
//! multiplexer is a stub executable, answering the task as the GTK window does.
//!
//! The profile `Work` holds the projects `BET` and `ALP`, and `Phone` holds `GAM` and `BET`; each
//! project saves a tab of its main session, which the stub lists as running.

mod fixture;
mod tabs;
mod tmux_stubs;
mod window;

pub use fixture::{Controller, Fixture, tab_title_modes, unconfigured_ghostty};
pub use tabs::{agents_panel, keys, row, selected, shows, tab, type_into};
pub use tmux_stubs::{
    ASK_ALPHA_PANE, agent_panes, ask_agent_panes, pane_folders, panes_listing, refusable_listing,
    session_tmux, shell_panes, two_agent_panes, untypeable_panes,
};
pub use window::{POLL_INTERVAL, Window};
