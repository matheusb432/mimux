use std::collections::HashMap;

use leptos::prelude::*;
use mimux_models::SessionName;

#[derive(Clone, Copy)]
pub(in crate::views::terminal) struct OpenTerminalSessions(pub RwSignal<Vec<SessionName>>);

#[derive(Clone, Copy)]
pub(in crate::views::terminal) struct TerminalSessionLabels(
    pub RwSignal<HashMap<SessionName, String>>,
);

pub(crate) fn provide_terminal_state() {
    provide_context(OpenTerminalSessions(RwSignal::new(Vec::new())));
    provide_context(TerminalSessionLabels(RwSignal::new(HashMap::new())));
}
