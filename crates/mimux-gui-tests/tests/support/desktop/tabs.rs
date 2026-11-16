//! Reads of the window shell's tabs, their terminals, and the Agents panel, and typing into a
//! tab's terminal.

use mimux_gui::window_shell::{
    WindowShell,
    agents::{self, AgentsPanelView},
    tabs::{NativeTabId, SessionTab},
};
use mimux_wire::{terminal::TerminalData, usage_display::UsageDisplayChoices};

use crate::support::screen;

/// The sessions of the window's tab row in order.
pub fn row(shell: &WindowShell) -> Vec<String> {
    shell
        .tabs()
        .sessions()
        .iter()
        .map(|tab| tab.session().name().to_string())
        .collect()
}

/// The window's tab keys in order, the picker's included.
pub fn keys(shell: &WindowShell) -> Vec<String> {
    shell
        .tabs()
        .inventory()
        .into_iter()
        .map(|tab| tab.key)
        .collect()
}

pub fn tab(shell: &WindowShell, session: &str) -> Option<NativeTabId> {
    shell
        .tabs()
        .sessions()
        .iter()
        .find(|tab| tab.session().name().as_ref() == session)
        .map(SessionTab::id)
}

pub fn shows(shell: &WindowShell, session: &str, text: &str) -> bool {
    tab(shell, session)
        .and_then(|id| shell.terminal(id))
        .is_some_and(|terminal| screen(terminal).contains(text))
}

pub fn selected(shell: &WindowShell) -> Option<NativeTabId> {
    shell
        .tab_row()
        .into_iter()
        .find(|entry| entry.selected)
        .map(|entry| entry.id)
}

/// The Agents panel as the window draws it now, with the default usage choices.
pub fn agents_panel(shell: &WindowShell) -> AgentsPanelView {
    shell.agents_panel(
        agents::current_agent_time(),
        &UsageDisplayChoices::default(),
    )
}

pub fn type_into(shell: &WindowShell, session: &str, text: &str) {
    shell
        .terminal(tab(shell, session).unwrap())
        .unwrap()
        .send_input(TerminalData::try_new(text.as_bytes().to_vec()).unwrap())
        .unwrap();
}
