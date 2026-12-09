use leptos::prelude::*;
use mimux_models::HostSession;

use super::{
    available_terminal_sessions::AvailableTerminalSessionsContext,
    terminal_model::terminal_tabs::{TerminalRail, TerminalTabDirection},
    terminal_rail_gesture::TerminalRailGesture,
    terminal_state::TerminalSessionsContext,
};

#[derive(Clone, Copy)]
pub(super) struct TerminalNavigation {
    rail: Memo<TerminalRail>,
    terminals: TerminalSessionsContext,
    available: AvailableTerminalSessionsContext,
    gesture: TerminalRailGesture,
}

impl TerminalNavigation {
    pub(super) fn provide(rail: Memo<TerminalRail>) {
        provide_context(Self {
            rail,
            terminals: expect_context(),
            available: expect_context(),
            gesture: expect_context(),
        });
    }

    pub(super) fn target(self, direction: TerminalTabDirection) -> Option<HostSession> {
        let current = self.terminals.active_terminal.get()?;
        // Until the session listing arrives, or when it fails, open tabs are the best evidence
        // of which sessions run, except those on away hosts.
        let running = self
            .available
            .session_names()
            .and_then(Result::ok)
            .unwrap_or_else(|| {
                let away = self.available.away_hosts();
                self.terminals.open_names().with(|open| {
                    open.iter()
                        .filter(|name| !away.runs(name))
                        .cloned()
                        .collect()
                })
            });
        self.rail
            .with(|rail| rail.step_session(&running, &current, direction))
    }

    pub(super) fn navigate(self, direction: TerminalTabDirection) -> bool {
        let Some(target) = untrack(|| self.target(direction)) else {
            return false;
        };
        self.gesture.navigate(target);
        true
    }
}
