//! Opening and closing the side panels, the Appearance panel in the slot and the Agents sidebar,
//! what follows from one opening or closing, and the Appearance panel's hooks into the window.

use std::rc::{Rc, Weak};

use mimux_gui::window_shell::side_panel::SidePanel;

use super::{SessionWindow, keyboard::KeyboardMoment, weak_handler};
use crate::{
    appearance_panel_widget::{
        AppearanceHooks, AppearanceLink, AppearancePanelWidget, ShaderStrip,
    },
    overlay_layer::OverlayLayer,
    shader_pictures::ShaderPictures,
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
        let sidebar_has_focus = self
            .agents
            .as_ref()
            .is_some_and(|agents| agents.column.has_focus());
        self.slot.has_focus() || sidebar_has_focus
    }

    /// Remembers whether the Agents sidebar and the Branches panel are open for the next launch,
    /// and moves the keyboard as [`KeyboardMoment::PanelChanged`] decides.
    pub(super) fn side_panel_changed(
        &self,
        change: SlotChange,
        terminal_shown: bool,
        appearance_open: bool,
    ) {
        let remembered = [Some(SidePanel::Agents), Some(SidePanel::Branches)];
        if remembered.contains(&change.closed) || remembered.contains(&change.opened) {
            self.save_window_state();
        }
        let moment = KeyboardMoment::PanelChanged {
            appearance_opened: change.opened == Some(SidePanel::Appearance),
        };
        self.move_keyboard(moment, terminal_shown, appearance_open);
    }
}

/// Offers the Appearance panel in the slot, choosing shaders on the stage's `strip` with
/// `pictures`.
pub(super) fn add_appearance_panel(
    session: &Weak<SessionWindow>,
    slot: &SidePanelView,
    layer: &OverlayLayer,
    appearance: AppearanceLink,
    (strip, pictures): (Rc<ShaderStrip>, Rc<ShaderPictures>),
) {
    let hooks = appearance_hooks(session, strip, pictures);
    slot.add(
        SidePanel::Appearance,
        AppearancePanelWidget::new(layer, appearance, hooks),
    );
}

/// Closes the Appearance panel as it asks, moves the cursor for the shaders it previews, and
/// shows its strip and pictures.
fn appearance_hooks(
    session: &Weak<SessionWindow>,
    strip: Rc<ShaderStrip>,
    pictures: Rc<ShaderPictures>,
) -> AppearanceHooks {
    let close = weak_handler(session, |session, ()| {
        session.close_side_panel(SidePanel::Appearance);
    });
    AppearanceHooks {
        close: Box::new(move || close(())),
        cursor_motion: Box::new(weak_handler(session, SessionWindow::preview_cursor_motion)),
        strip: Some(strip),
        pictures: Some(pictures),
    }
}
