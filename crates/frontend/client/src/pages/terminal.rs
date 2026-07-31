//! Terminal picker, session UI, state, and browser runtime.

mod api;
mod terminal_model;
mod terminal_navigation;
mod terminal_picker_view;
mod terminal_runtime;
mod terminal_session_actions;
mod terminal_session_renderer_host;
mod terminal_session_state;
mod terminal_state;
mod terminal_view;
mod ui;

pub(crate) use terminal_navigation::{TerminalNavigation, TerminalTarget};
pub(crate) use terminal_picker_view::TerminalPickerView;
use terminal_session_actions::TerminalSessionActions;
use terminal_session_renderer_host::TerminalSessionRendererHost;
use terminal_session_state::{MountedTerminalCapabilities, TerminalSessionState};
pub(crate) use terminal_state::provide_terminal_state;
use terminal_state::{CommandPaletteVisibility, OpenTerminalSessions, TerminalSessionLabels};
pub(crate) use terminal_view::TerminalView;
