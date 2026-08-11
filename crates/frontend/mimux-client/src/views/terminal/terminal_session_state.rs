use leptos::prelude::*;
use mimux_transport::client::ConnState;

use super::{TerminalMode, terminal_model::TerminalModifier};

/// Session-local reactive state shared by one persistent renderer and its interaction chrome.
#[derive(Clone, Copy)]
pub(in crate::views::terminal) struct TerminalSessionState {
    pub armed_modifier: RwSignal<Option<TerminalModifier>>,
    pub mode: RwSignal<Option<TerminalMode>>,
    pub connection: RwSignal<ConnState>,
    pub input_focused: RwSignal<bool>,
}

impl TerminalSessionState {
    pub(in crate::views::terminal) fn new() -> Self {
        Self {
            armed_modifier: RwSignal::new(None),
            mode: RwSignal::new(None),
            connection: RwSignal::new(ConnState::Connecting),
            input_focused: RwSignal::new(false),
        }
    }
}
