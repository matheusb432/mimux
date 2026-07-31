use std::collections::HashMap;

use leptos::prelude::*;
use models::SessionName;

#[derive(Clone, Copy)]
pub(in crate::pages::terminal) struct OpenTerminalSessions(pub RwSignal<Vec<SessionName>>);

#[derive(Clone, Copy)]
pub(in crate::pages::terminal) struct TerminalSessionLabels(
    pub RwSignal<HashMap<SessionName, String>>,
);

#[derive(Clone, Copy)]
pub(in crate::pages::terminal) struct CommandPaletteVisibility(pub RwSignal<bool>);

pub(crate) fn provide_terminal_state() {
    provide_context(OpenTerminalSessions(RwSignal::new(Vec::new())));
    provide_context(TerminalSessionLabels(RwSignal::new(HashMap::new())));
    provide_context(CommandPaletteVisibility(RwSignal::new(false)));
}
