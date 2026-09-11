use leptos::prelude::*;
use mimux_transport::client::ConnState;

/// Session-local reactive state owned by one persistent renderer.
#[derive(Clone, Copy)]
pub(in crate::views::terminal) struct TerminalSessionState {
    pub connection: RwSignal<ConnState>,
}

impl TerminalSessionState {
    pub(in crate::views::terminal) fn new() -> Self {
        Self {
            connection: RwSignal::new(ConnState::Connecting),
        }
    }
}
