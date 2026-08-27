use leptos::prelude::*;
use mimux_transport::client::ConnState;

use super::terminal_model::terminal_backspace_repeat::TerminalRendererKeyEventFeed;

/// Session-local reactive state owned by one persistent renderer.
#[derive(Clone, Copy)]
pub(in crate::views::terminal) struct TerminalSessionState {
    pub connection: RwSignal<ConnState>,
    pub renderer_key_event_feed: RwSignal<TerminalRendererKeyEventFeed>,
}

impl TerminalSessionState {
    pub(in crate::views::terminal) fn new() -> Self {
        Self {
            connection: RwSignal::new(ConnState::Connecting),
            renderer_key_event_feed: RwSignal::new(
                TerminalRendererKeyEventFeed::AwaitingFirstEmission,
            ),
        }
    }
}
