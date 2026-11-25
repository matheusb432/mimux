//! The quake's session list over the terminal, for a window that offers it, and the model the
//! list's keys and rows drive.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use gtk4::glib;
use mimux_gui::quake::list::{QuakeContext, QuakeList, QuakeListCommand, QuakeListView};

use super::{SessionWindow, weak_handler};
use crate::{quake_overlay::QuakeOverlay, window_view::WindowView};

pub(super) struct SessionList {
    pub(super) overlay: Rc<QuakeOverlay>,
    pub(super) model: RefCell<QuakeList>,
}

impl SessionList {
    /// Adds the list over `stage`, above the overlays already there; a press elsewhere on the
    /// stage closes it.
    pub(super) fn new(session: &Weak<SessionWindow>, stage: &gtk4::Overlay) -> Self {
        let overlay = QuakeOverlay::new(
            Rc::new(weak_handler(session, SessionWindow::quake_command)),
            glib::host_name().to_string(),
        );
        stage.add_overlay(overlay.widget());
        overlay.close_on_press_outside(stage);
        Self {
            overlay,
            model: RefCell::new(QuakeList::default()),
        }
    }

    /// Draws the list; returns whether it let the keyboard go now.
    pub(super) fn show(&self, view: &WindowView, list: Option<&QuakeListView>) -> bool {
        let uncovered = view.palette.is_none() && view.catalog_editor.is_none();
        self.overlay.show(list, uncovered, &view.host_monograms)
    }
}

impl SessionWindow {
    /// Closes the quake's session list, unless the quake holds no session; redraw afterwards.
    pub(super) fn close_quake_list(&self) {
        if let Some(list) = &self.session_list {
            let shell = self.shell.borrow();
            list.model
                .borrow_mut()
                .command(QuakeListCommand::Close, &QuakeContext::from_shell(&shell));
        }
    }

    /// Runs a quake list command and applies its effect to the shell.
    pub(super) fn quake_command(&self, command: QuakeListCommand) {
        let Some(list) = &self.session_list else {
            return;
        };
        if matches!(command, QuakeListCommand::Toggle | QuakeListCommand::NewTab)
            && !self.shell.borrow_mut().close_catalog_editor()
        {
            self.refresh();
            return;
        }
        let effect = {
            let shell = self.shell.borrow();
            list.model
                .borrow_mut()
                .command(command, &QuakeContext::from_shell(&shell))
        };
        if let Some(effect) = effect {
            effect.apply(&mut self.shell.borrow_mut());
        }
        self.refresh();
    }
}
