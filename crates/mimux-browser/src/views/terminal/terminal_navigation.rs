use leptos::prelude::*;
use mimux_models::HostSession;

use super::{
    terminal_model::terminal_tabs::{
        TerminalTabDirection, VisibleTerminalTab, step_workspace_session,
    },
    terminal_rail_gesture::TerminalRailGesture,
    terminal_state::{TerminalSessions, TerminalSessionsContext},
};

#[derive(Clone, Copy)]
pub(super) struct TerminalNavigation {
    tabs: Memo<Vec<VisibleTerminalTab>>,
    terminals: TerminalSessionsContext,
    rail: TerminalRailGesture,
}

impl TerminalNavigation {
    pub(super) fn provide(tabs: Memo<Vec<VisibleTerminalTab>>) {
        provide_context(Self {
            tabs,
            terminals: expect_context(),
            rail: expect_context(),
        });
    }

    pub(super) fn target(self, direction: TerminalTabDirection) -> Option<HostSession> {
        let current = self.terminals.active_terminal.get()?;
        let open = self.terminals.sessions.with(TerminalSessions::names);
        self.tabs
            .with(|tabs| step_workspace_session(tabs, &open, &current, direction))
    }

    pub(super) fn navigate(self, direction: TerminalTabDirection) -> bool {
        let Some(target) = untrack(|| self.target(direction)) else {
            return false;
        };
        self.rail.navigate(target);
        true
    }
}
