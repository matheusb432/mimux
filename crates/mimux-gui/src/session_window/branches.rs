//! The Branches panel's push and box sync commands and its redraws.

use std::rc::{Rc, Weak};

use mimux_gui::window_shell::{agents::current_agent_time, side_panel::SidePanel};

use super::{SessionWindow, weak_handler};
use crate::{
    branches_panel::{BranchesPanel, BranchesPanelCommand},
    overlay_layer::OverlayLayer,
    side_panel_view::SidePanelView,
};

/// Offers the Branches panel in `slot`.
pub(super) fn add_branches_panel(
    session: &Weak<SessionWindow>,
    slot: &SidePanelView,
    layer: &OverlayLayer,
) -> Rc<BranchesPanel> {
    let panel = BranchesPanel::new(
        layer,
        Rc::new(weak_handler(session, SessionWindow::branches_command)),
    );
    slot.add(SidePanel::Branches, Rc::clone(&panel) as _);
    panel
}

impl SessionWindow {
    fn branches_command(&self, command: BranchesPanelCommand) {
        {
            let mut shell = self.shell.borrow_mut();
            match command {
                BranchesPanelCommand::PushBranch(project) => shell.push_branch(&project),
                BranchesPanelCommand::UpdateBoxSync { project, enabled } => {
                    shell.update_box_sync(&project, enabled);
                }
                BranchesPanelCommand::AskPushAll => shell.ask_push_all(),
                BranchesPanelCommand::ConfirmPushAll => shell.confirm_push_all(),
                BranchesPanelCommand::CancelPushAll => shell.cancel_push_all(),
                BranchesPanelCommand::Close => shell.close_side_panel(SidePanel::Branches),
            }
        }
        self.refresh();
    }

    /// Redraws an open Branches panel, whose notices expire without a redraw of the window.
    pub(super) fn refresh_branches(&self) {
        let Some(panel) = &self.branches else {
            return;
        };
        let view = {
            let shell = self.shell.borrow();
            if !shell.shows_side_panel(SidePanel::Branches) {
                return;
            }
            shell.branches_view(current_agent_time())
        };
        panel.show(&view);
    }
}
