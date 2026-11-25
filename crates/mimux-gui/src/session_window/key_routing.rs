//! Where the window's key presses go before the terminal sees them, and moving the keyboard to
//! the surface that [`keyboard_target`] picks.

use std::rc::Rc;

use gtk4::{gdk, glib, prelude::*};
use mimux_gui::{
    key_classes::{is_enter, is_plain},
    task_picker_keys::{TaskPickerKey, task_picker_key},
    window_shell::{
        palette::PaletteCommand,
        side_panel::{SidePanel, SidePanelSide},
        status_card::{EnterOutcome, EnterPress},
    },
};

use super::{
    SessionWindow,
    keyboard::{KeyboardHolders, KeyboardMoment, KeyboardTarget, Surface, keyboard_target},
};
use crate::{inbox_keys::is_jump_chord, tab_actions::TabAction, window_view::Page};

impl SessionWindow {
    pub(super) fn connect_keys(self: &Rc<Self>) {
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to = session)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |controller, key, keycode, modifiers| {
                if is_control(key) {
                    session.content.set_control_held(true);
                }
                // The Resume confirmation holds the keyboard, so neither the window's bindings nor
                // the terminal or the sidebar beneath it see a key.
                if let Some(resume) = session.open_resume() {
                    return resume.hold_key(key, modifiers);
                }
                // So does a panel on the overlay layer, which takes its own keys.
                if session.layer.holds_keyboard() {
                    return glib::Propagation::Proceed;
                }
                if session.capabilities.agents_inbox && is_jump_chord(key, modifiers) {
                    session.jump_to_waiting_agent();
                    return glib::Propagation::Stop;
                }
                if let Some(routed) = session.task_picker_key(controller, key, keycode, modifiers) {
                    return routed;
                }
                if let Some(routed) =
                    session.catalog_editor_key(controller, key, keycode, modifiers)
                {
                    return routed;
                }
                if key == gdk::Key::Escape
                    && is_plain(modifiers)
                    && !session.side_panel_has_focus()
                    && session.dismiss_palette()
                {
                    return glib::Propagation::Stop;
                }
                if is_enter(key) && session.press_enter(modifiers) {
                    return glib::Propagation::Stop;
                }
                // Window keybindings, such as switching tabs, also act over the palette.
                if session
                    .content
                    .window_key(controller, key, keycode, modifiers)
                {
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            }
        ));
        keys.connect_key_released(glib::clone!(
            #[weak(rename_to = session)]
            self,
            move |_, key, _, _| {
                if is_enter(key) {
                    session.shell.borrow_mut().release_enter();
                }
                if is_control(key) {
                    session.content.set_control_held(false);
                }
            }
        ));
        self.window.add_controller(keys);
    }

    /// Where a key goes while the task picker shows, which then takes every key: its own keys act
    /// before window keybindings, which claim some of them, and no key reaches the terminal
    /// beneath it. `None` while the picker is closed.
    fn task_picker_key(
        &self,
        controller: &gtk4::EventControllerKey,
        key: gdk::Key,
        keycode: u32,
        modifiers: gdk::ModifierType,
    ) -> Option<glib::Propagation> {
        let field = self.task_picker.focused_field()?;
        let routed = task_picker_key(key, modifiers, field, || {
            self.content.window_key(controller, key, keycode, modifiers)
        });
        Some(match routed {
            TaskPickerKey::Command(command) => {
                self.task_picker_command(command);
                glib::Propagation::Stop
            }
            TaskPickerKey::Field if self.task_picker.holds_keyboard() => glib::Propagation::Proceed,
            TaskPickerKey::Bound | TaskPickerKey::Field => glib::Propagation::Stop,
        })
    }

    /// Performs the shown tab's status card action, as its button would, when Enter does;
    /// returns whether the key stops at the window, as the action's Enter and its repeats do.
    fn press_enter(&self, modifiers: gdk::ModifierType) -> bool {
        let press = EnterPress {
            modified: !is_plain(modifiers),
            terminal_focused: self.content.terminal_focused(),
        };
        let outcome = self.shell.borrow_mut().press_enter(press);
        match outcome {
            EnterOutcome::Perform(id, action) => WidgetExt::activate_action(
                &self.window,
                TabAction::from(action).detailed(),
                Some(&id.get().to_variant()),
            )
            .is_ok(),
            EnterOutcome::Swallow => true,
            EnterOutcome::Pass => false,
        }
    }

    /// Steps the shown palette back, which hides it once nothing else is left to dismiss; false
    /// while no palette shows.
    fn dismiss_palette(&self) -> bool {
        if !self.shell.borrow().palette_shown() {
            return false;
        }
        self.palette_command(PaletteCommand::Dismiss);
        true
    }

    /// Moves the keyboard as [`keyboard_target`] decides at `moment`, while the page shows a
    /// terminal when `terminal_shown` and the slot the Appearance panel when `appearance_open`.
    pub(super) fn move_keyboard(
        &self,
        moment: KeyboardMoment,
        terminal_shown: bool,
        appearance_open: bool,
    ) {
        let quake_list_open = self
            .session_list
            .as_ref()
            .is_some_and(|list| list.overlay.holds_keyboard());
        let holders = KeyboardHolders {
            terminal_shown,
            open: [
                (Surface::Resume, self.resume_open()),
                (Surface::TaskPicker, self.task_picker.is_open()),
                (Surface::CatalogEditor, self.catalog_editor.is_open()),
                (Surface::Palette, self.palette.is_open()),
                (Surface::QuakeList, quake_list_open),
                (Surface::Inbox, self.inbox_holds_keyboard()),
                (Surface::Viewer, self.viewer_open()),
                (Surface::Appearance, appearance_open),
            ]
            .into_iter()
            .filter_map(|(surface, open)| open.then_some(surface))
            .collect(),
        };
        match keyboard_target(&holders, moment) {
            Some(KeyboardTarget::Terminal) => self.content.focus_terminal(),
            Some(KeyboardTarget::TaskPicker) => self.task_picker.focus(),
            Some(KeyboardTarget::CatalogEditor) => self.catalog_editor.focus(),
            Some(KeyboardTarget::Palette) => self.palette.focus(),
            Some(KeyboardTarget::QuakeList) => {
                if let Some(list) = &self.session_list {
                    list.overlay.focus();
                }
            }
            Some(KeyboardTarget::Inbox) => {
                if let Some(sheet) = &self.inbox {
                    sheet.focus();
                }
            }
            None => {}
        }
    }

    /// Moves the keyboard at `moment`, between redraws, over the page the last redraw showed.
    fn move_keyboard_between_redraws(&self, moment: KeyboardMoment) {
        let appearance_open =
            self.shell.borrow().side_panel(SidePanelSide::End) == Some(SidePanel::Appearance);
        let terminal_shown = matches!(self.page_shown.get(), Some(Page::Terminal(_)));
        self.move_keyboard(moment, terminal_shown, appearance_open);
    }

    /// Gives the keyboard back once a control let it go, as [`KeyboardMoment::Released`] decides.
    pub(super) fn return_keyboard(&self) {
        self.move_keyboard_between_redraws(KeyboardMoment::Released);
    }

    /// Gives the keyboard back to the shown terminal after pasted paths reached it, unless
    /// something outside the content area, such as a panel on the overlay layer or the Agents
    /// panel, holds it.
    pub(super) fn return_keyboard_after_paste(&self) {
        let content = self.content.widget().upcast_ref::<gtk4::Widget>();
        let keyboard_on_content = gtk4::prelude::RootExt::focus(&self.window)
            .is_none_or(|focus| &focus == content || focus.is_ancestor(content));
        if keyboard_on_content {
            self.move_keyboard_between_redraws(KeyboardMoment::PastedOnContent);
        }
    }
}

fn is_control(key: gdk::Key) -> bool {
    matches!(key, gdk::Key::Control_L | gdk::Key::Control_R)
}
