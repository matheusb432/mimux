//! The needs-you inbox of a window that offers it: the sheet over the terminal, the strip's and
//! the sheet's commands, and the jump to the agent that waited longest, which the window's fixed
//! chord and Mimux Shell's waiting-agent shortcut ask for.

use std::rc::{Rc, Weak};

use mimux_gui::window_shell::agents::inbox::InboxCommand;

use super::{SessionWindow, weak_handler};
use crate::agents_inbox_sheet::InboxSheet;

/// Adds the sheet over `stage`, above the overlays already there; a press elsewhere on the stage
/// closes it.
pub(super) fn inbox_sheet(session: &Weak<SessionWindow>, stage: &gtk4::Overlay) -> Rc<InboxSheet> {
    let sheet = InboxSheet::new(Rc::new(weak_handler(session, SessionWindow::inbox_command)));
    stage.add_overlay(sheet.widget());
    sheet.close_on_press_outside(stage);
    sheet
}

impl SessionWindow {
    /// Runs what the owner did in the strip or the sheet.
    pub(super) fn inbox_command(&self, command: InboxCommand) {
        self.shell.borrow_mut().agents_inbox_command(command);
        self.refresh();
    }

    /// Shows the agent that waited longest, or the next one when it shows already.
    pub(crate) fn jump_to_waiting_agent(&self) {
        self.shell.borrow_mut().jump_to_waiting_agent();
        self.refresh();
    }

    /// Whether the sheet shows, holding the keyboard.
    pub(super) fn inbox_holds_keyboard(&self) -> bool {
        self.inbox
            .as_ref()
            .is_some_and(|sheet| sheet.holds_keyboard())
    }
}
