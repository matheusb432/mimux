//! Opening and closing the side panels, the Appearance panel in the slot and the Agents sidebar,
//! what follows from one opening or closing, and the Appearance panel's hooks into the window.

use std::rc::Weak;

use mimux_gui::window_shell::side_panel::SidePanel;

use super::{Chrome, SessionWindow, keyboard::KeyboardMoment, weak_handler};
use crate::{
    appearance_panel_widget::{AppearanceHooks, AppearanceLink, AppearancePanelWidget},
    overlay_layer::OverlayLayer,
    side_panel_view::{SidePanelView, SlotChange},
};

impl SessionWindow {
    /// Moves the cursor that custom shaders read while `moving`, as a preview of a cursor or
    /// trail shader asks, without touching the shown session's cursor, input, or program.
    pub(crate) fn preview_cursor_motion(&self, moving: bool) {
        self.content.set_cursor_motion(moving);
    }

    /// Shows `panel` in the slot, or hides it while it shows; false when the window does not
    /// offer it, as the quake does not offer Agents.
    pub(super) fn toggle_side_panel(&self, panel: SidePanel) -> bool {
        let toggled = self.shell.borrow_mut().toggle_side_panel(panel);
        if toggled {
            self.refresh();
        }
        toggled
    }

    /// Hides `panel` while it shows.
    fn close_side_panel(&self, panel: SidePanel) {
        let shown = self.shell.borrow().shows_side_panel(panel);
        if shown {
            self.shell.borrow_mut().close_side_panel(panel);
            self.refresh();
        }
    }

    /// Follows a header toggle; matching it to the slot during redraw changes nothing.
    pub(super) fn show_side_panel(&self, panel: SidePanel, open: bool) {
        if self.shell.borrow().shows_side_panel(panel) == open {
            return;
        }
        {
            let mut shell = self.shell.borrow_mut();
            if open {
                shell.open_side_panel(panel);
            } else {
                shell.close_side_panel(panel);
            }
        }
        self.refresh();
    }

    /// Whether a shown side panel holds the keyboard, so it can handle dismissal first.
    pub(super) fn side_panel_has_focus(&self) -> bool {
        let sidebar_has_focus = match &self.chrome {
            Chrome::Main(main) => main.column.has_focus(),
            Chrome::Quake(_) | Chrome::Ask(_) => false,
        };
        self.slot.has_focus() || sidebar_has_focus
    }

    /// Remembers whether Agents is the open panel for the next launch, and moves the keyboard as
    /// [`KeyboardMoment::PanelChanged`] decides.
    pub(super) fn side_panel_changed(
        &self,
        change: SlotChange,
        terminal_shown: bool,
        appearance_open: bool,
    ) {
        let agents = Some(SidePanel::Agents);
        if change.closed == agents || change.opened == agents {
            self.save_window_state(change.opened == agents);
        }
        let moment = KeyboardMoment::PanelChanged {
            appearance_opened: change.opened == Some(SidePanel::Appearance),
        };
        self.move_keyboard(moment, terminal_shown, appearance_open);
    }
}

/// Offers the Appearance panel in the slot.
pub(super) fn add_appearance_panel(
    session: &Weak<SessionWindow>,
    slot: &SidePanelView,
    layer: &OverlayLayer,
    appearance: AppearanceLink,
) {
    slot.add(
        SidePanel::Appearance,
        AppearancePanelWidget::new(layer, appearance, appearance_hooks(session)),
    );
}

/// Closes the Appearance panel as it asks, and moves the cursor for the shaders it previews.
fn appearance_hooks(session: &Weak<SessionWindow>) -> AppearanceHooks {
    let close = weak_handler(session, |session, ()| {
        session.close_side_panel(SidePanel::Appearance);
    });
    AppearanceHooks {
        close: Box::new(move || close(())),
        cursor_motion: Box::new(weak_handler(session, SessionWindow::preview_cursor_motion)),
    }
}
