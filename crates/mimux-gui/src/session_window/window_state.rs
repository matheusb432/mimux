//! What the window remembers between launches: whether its Agents sidebar is open, its width, its
//! pins, and whether its Closed list is unfolded.

use mimux_gui::{
    session_window_state::{SessionWindowState, SessionWindowStateFile},
    window_shell::{WindowShell, side_panel::SidePanel},
};

use super::SessionWindow;
use crate::agents_column::COLUMN_WIDTH_DEFAULT_PX;

impl SessionWindow {
    /// Remembers for the next launch whether the Agents sidebar is open, its width, and the
    /// pinned sessions.
    pub(super) fn save_window_state(&self, agents_panel_open: bool) {
        let (Some(writer), Some(agents)) = (&self.window_state, &self.agents) else {
            return;
        };
        let shell = self.shell.borrow();
        writer.save(&SessionWindowState {
            agents_panel_open,
            agents_panel_width: Some(agents.column.width()),
            pinned_agent_sessions: shell.pinned_agent_sessions().to_vec(),
            agents_closed_open: shell.agent_closed_list_open(),
            agents_branches_folded: !shell.branches_open(),
        });
    }
}

/// Reopens the Agents sidebar and restores its pins as the window remembered them, and returns
/// the sidebar's remembered width.
pub(super) fn restore_remembered_state(
    shell: &mut WindowShell,
    file: Option<&SessionWindowStateFile>,
) -> u32 {
    let remembered = remembered_state(file);
    if remembered.agents_panel_open {
        shell.open_side_panel(SidePanel::Agents);
    }
    shell.restore_agent_pins(remembered.pinned_agent_sessions);
    shell.restore_agent_closed_list(remembered.agents_closed_open);
    shell.restore_branches_open(!remembered.agents_branches_folded);
    remembered
        .agents_panel_width
        .unwrap_or(COLUMN_WIDTH_DEFAULT_PX)
}

/// What the window remembered at its last launch; an unreadable file starts from the defaults.
fn remembered_state(file: Option<&SessionWindowStateFile>) -> SessionWindowState {
    file.map_or_default(|file| {
        file.load().unwrap_or_else(|error| {
            eprintln!("the window's remembered state was not read: {error:#}");
            SessionWindowState::default()
        })
    })
}
