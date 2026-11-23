//! The confirmation a Resume asks for, after the MUX-0343 decisions: a card in the Agents sidebar's
//! glass over the whole stage, never a native or Adwaita dialog. It names the host and directory
//! the thread's new session starts in and the exact command it types there; Resume confirms, and
//! Cancel, Esc, or a click beside the card dismisses it. Its button waits while the resume runs;
//! a failure says why on the card.
//!
//! The card holds the keyboard while it shows and gives it back where it was once dismissed. It
//! draws the window shell's [`AgentResumePromptView`] and reports its buttons as
//! [`AgentsPanelCommand`]s, as the sidebar does.

use std::cell::RefCell;

use gtk4::{gdk, glib, prelude::*};
use mimux_gui::{
    key_classes::{holds_chord_modifier, main_key},
    window_shell::agents::{AgentResumePromptView, AgentResumeStage},
};

use crate::{
    agents_panel::{AgentsPanelCommand, AgentsPanelHandler},
    motion::Motion,
};

const CARD_WIDTH_PX: i32 = 480;
const CARD_MARGIN_PX: i32 = 24;
const CARD_SPACING_PX: i32 = 12;
const FACT_SPACING_PX: i32 = 4;
const BUTTON_SPACING_PX: i32 = 8;

pub(crate) struct ResumeModal {
    /// The scrim over the stage, which fades while the card rises.
    layer: gtk4::Box,
    motion: Motion,
    card: gtk4::Box,
    thread: gtk4::Label,
    host: gtk4::Label,
    directory: gtk4::Label,
    command: gtk4::Label,
    error: gtk4::Label,
    cancel: gtk4::Button,
    confirm: gtk4::Button,
    shown: RefCell<Option<AgentResumePromptView>>,
    /// What had the keyboard before the card took it.
    focus_before: RefCell<Option<glib::WeakRef<gtk4::Widget>>>,
}

impl ResumeModal {
    pub(crate) fn new(handler: &AgentsPanelHandler) -> Self {
        let heading = gtk4::Label::builder()
            .label("Resume this thread?")
            .xalign(0.0)
            .css_classes(["agents-resume-heading"])
            .build();
        let thread = gtk4::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .css_classes(["agents-resume-thread"])
            .build();
        let host = fact_value();
        let directory = fact_value();
        directory.set_wrap_mode(gtk4::pango::WrapMode::Char);
        let command = gtk4::Label::builder()
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::Char)
            .xalign(0.0)
            .selectable(true)
            .css_classes(["agents-resume-command"])
            .build();
        let note = gtk4::Label::builder()
            .label("It starts a new session there, which takes up the same thread.")
            .wrap(true)
            .xalign(0.0)
            .css_classes(["agents-resume-note"])
            .build();
        let error = gtk4::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .visible(false)
            .css_classes(["agents-resume-error"])
            .build();
        let (buttons, cancel, confirm) = buttons(handler);
        let card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(CARD_SPACING_PX)
            .css_classes(["agents-resume-card"])
            .build();
        card.append(&heading);
        card.append(&thread);
        card.append(&fact("Host", &host));
        card.append(&fact("Directory", &directory));
        card.append(&fact("Runs", &command));
        card.append(&note);
        card.append(&error);
        card.append(&buttons);
        // Clicks on the card stay on it; the scrim beside it dismisses.
        let held = gtk4::GestureClick::new();
        held.connect_pressed(|gesture, _, _, _| {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
        });
        card.add_controller(held);
        let clamp = libadwaita::Clamp::builder()
            .maximum_size(CARD_WIDTH_PX)
            .tightening_threshold(CARD_WIDTH_PX)
            .child(&card)
            .valign(gtk4::Align::Center)
            .hexpand(true)
            .margin_start(CARD_MARGIN_PX)
            .margin_end(CARD_MARGIN_PX)
            .build();
        let layer = gtk4::Box::builder()
            .hexpand(true)
            .vexpand(true)
            .css_classes(["agents-resume"])
            .build();
        let beside = gtk4::GestureClick::new();
        let dismissed = handler.clone();
        beside.connect_released(move |gesture, _, _, _| {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            dismissed(AgentsPanelCommand::CancelResume);
        });
        layer.add_controller(beside);
        let motion = Motion::rising_within(&layer, &clamp);
        layer.append(motion.widget());
        Self {
            layer,
            motion,
            card,
            thread,
            host,
            directory,
            command,
            error,
            cancel,
            confirm,
            shown: RefCell::new(None),
            focus_before: RefCell::new(None),
        }
    }

    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.layer
    }

    pub(crate) fn is_open(&self) -> bool {
        self.motion.is_open()
    }

    /// Shows `view` over the stage, or dismisses the card without one, giving the keyboard back
    /// to what had it before; returns whether the card closed now and nothing took the keyboard
    /// back, so the window gives it to the terminal.
    pub(crate) fn show(&self, view: Option<&AgentResumePromptView>) -> bool {
        let Some(view) = view else {
            let was_open = self.motion.is_open();
            self.motion.close();
            self.shown.replace(None);
            let before = self.focus_before.take().and_then(|before| before.upgrade());
            let restored = before.is_some_and(|widget| {
                widget.is_mapped() && widget.is_sensitive() && widget.grab_focus()
            });
            return was_open && !restored;
        };
        if self.shown.borrow().as_ref() == Some(view) {
            return false;
        }
        self.thread.set_label(&view.title);
        self.host.set_label(&view.host);
        self.directory.set_label(&view.directory);
        self.command.set_label(&view.command);
        let error = match &view.stage {
            AgentResumeStage::Ready { error } => error.as_deref(),
            AgentResumeStage::Resuming => None,
        };
        self.error.set_label(error.unwrap_or_default());
        self.error.set_visible(error.is_some());
        let pressable = view.stage != AgentResumeStage::Resuming;
        let was_pressable = self.confirm.is_sensitive();
        self.confirm.set_sensitive(pressable);
        self.confirm.set_label(match &view.stage {
            AgentResumeStage::Ready { error: Some(_) } => "Try again",
            AgentResumeStage::Ready { error: None } => "Resume",
            AgentResumeStage::Resuming => "Resuming…",
        });
        let opening = !self.motion.is_open();
        if opening {
            let before = self.layer.root().and_then(|root| root.focus());
            self.focus_before
                .replace(before.map(|widget| widget.downgrade()));
        }
        self.motion.open();
        if opening || pressable != was_pressable {
            self.focus_default();
        }
        self.shown.replace(Some(view.clone()));
        false
    }

    /// Keeps the keyboard on the card while it shows: Esc cancels, Tab, Shift+Tab, and the arrows
    /// move between its buttons, and Enter presses the focused one, or the confirming one. Other
    /// keys reach the card only while it has the keyboard, which they otherwise bring back to it.
    pub(crate) fn hold_key(
        &self,
        key: gdk::Key,
        modifiers: gdk::ModifierType,
    ) -> glib::Propagation {
        let chord = holds_chord_modifier(modifiers);
        match main_key(key) {
            gdk::Key::Escape if !chord => self.cancel.emit_clicked(),
            gdk::Key::Tab | gdk::Key::Right | gdk::Key::Down => {
                self.move_focus(modifiers.contains(gdk::ModifierType::SHIFT_MASK));
            }
            gdk::Key::ISO_Left_Tab | gdk::Key::Left | gdk::Key::Up => self.move_focus(true),
            gdk::Key::Return if !chord => {
                let pressed = if self.cancel.has_focus() {
                    &self.cancel
                } else {
                    &self.confirm
                };
                if pressed.is_sensitive() {
                    pressed.emit_clicked();
                }
            }
            _ if self.holds_focus() => return glib::Propagation::Proceed,
            _ => self.focus_default(),
        }
        glib::Propagation::Stop
    }

    /// Whether the keyboard is on the card, such as on a button or a fact it selects.
    fn holds_focus(&self) -> bool {
        self.layer
            .root()
            .and_then(|root| root.focus())
            .is_some_and(|focus| focus.is_ancestor(&self.card))
    }

    /// Gives the keyboard to the confirming button, or to Cancel while that waits.
    fn focus_default(&self) {
        if self.confirm.is_sensitive() {
            self.confirm.grab_focus();
        } else {
            self.cancel.grab_focus();
        }
    }

    /// Moves the keyboard to the next button that can take it, or the previous one, wrapping.
    fn move_focus(&self, backward: bool) {
        let buttons: Vec<&gtk4::Button> = [&self.cancel, &self.confirm]
            .into_iter()
            .filter(|button| button.is_sensitive())
            .collect();
        let focused = buttons.iter().position(|button| button.has_focus());
        let next = match (focused, backward) {
            (Some(index), false) => (index + 1) % buttons.len(),
            (Some(index), true) => (index + buttons.len() - 1) % buttons.len(),
            (None, false) => 0,
            (None, true) => buttons.len() - 1,
        };
        buttons[next].grab_focus();
    }
}

/// Cancel and Resume at the card's end, with each button.
fn buttons(handler: &AgentsPanelHandler) -> (gtk4::Box, gtk4::Button, gtk4::Button) {
    let cancel = gtk4::Button::builder()
        .label("Cancel")
        .css_classes(["agent-answer", "agents-resume-cancel"])
        .build();
    let confirm = gtk4::Button::builder()
        .label("Resume")
        .css_classes(["agent-answer", "primary", "agents-resume-confirm"])
        .build();
    let cancelled = handler.clone();
    cancel.connect_clicked(move |_| cancelled(AgentsPanelCommand::CancelResume));
    let confirmed = handler.clone();
    confirm.connect_clicked(move |_| confirmed(AgentsPanelCommand::ConfirmResume));
    let buttons = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(BUTTON_SPACING_PX)
        .halign(gtk4::Align::End)
        .css_classes(["agents-resume-buttons"])
        .build();
    buttons.append(&cancel);
    buttons.append(&confirm);
    (buttons, cancel, confirm)
}

/// A fact's value beside its name, such as the host.
fn fact_value() -> gtk4::Label {
    gtk4::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .selectable(true)
        .css_classes(["agents-resume-value"])
        .build()
}

/// `value` under its small `name`.
fn fact(name: &str, value: &gtk4::Label) -> gtk4::Box {
    let line = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(FACT_SPACING_PX)
        .build();
    line.append(
        &gtk4::Label::builder()
            .label(name)
            .xalign(0.0)
            .css_classes(["agents-resume-name"])
            .build(),
    );
    line.append(value);
    line
}
