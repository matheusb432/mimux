use leptos::prelude::*;

#[derive(Clone, Copy)]
pub(super) struct TerminalSessionActions {
    reconnect: Callback<()>,
}

impl TerminalSessionActions {
    pub(super) fn new(reconnect: Callback<()>) -> Self {
        Self { reconnect }
    }

    pub(super) fn reconnect(self) {
        self.reconnect.run(());
    }
}
