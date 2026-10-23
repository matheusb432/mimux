//! The card over a terminal surface whose terminal is not attached: connecting, disconnected with
//! a retry, or stopped with a reopen.

use std::{cell::Cell, rc::Rc};

use gtk4::prelude::*;
use mimux_gui::{
    tab_terminal::AttachmentState,
    window_shell::{TabStop, tabs::NativeTabId},
};

use crate::tab_actions::TabAction;

#[derive(Clone)]
pub(crate) struct SurfaceStatus {
    scrim: gtk4::Box,
    spinner: gtk4::Spinner,
    title: gtk4::Label,
    detail: gtk4::Label,
    action: gtk4::Button,
    /// Whether the terminal needs the card.
    active: Rc<Cell<bool>>,
    /// Whether its tab is the shown one.
    shown: Rc<Cell<bool>>,
}

/// What the card offers.
#[derive(Clone, Copy)]
enum StatusAction {
    Retry,
    Reopen,
}

impl SurfaceStatus {
    pub(crate) fn new(id: NativeTabId) -> Self {
        let spinner = gtk4::Spinner::new();
        let title = gtk4::Label::builder().css_classes(["title-4"]).build();
        let detail = gtk4::Label::builder()
            .wrap(true)
            .justify(gtk4::Justification::Center)
            .max_width_chars(48)
            .css_classes(["surface-status-detail"])
            .build();
        let action = gtk4::Button::builder()
            .halign(gtk4::Align::Center)
            .css_classes(["pill"])
            .build();
        action.set_action_target_value(Some(&id.get().to_variant()));
        let card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(10)
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::Center)
            .hexpand(true)
            .vexpand(true)
            .css_classes(["surface-status-card"])
            .build();
        card.append(&spinner);
        card.append(&title);
        card.append(&detail);
        card.append(&action);
        let scrim = gtk4::Box::builder()
            .css_classes(["surface-status"])
            .visible(false)
            .build();
        scrim.append(&card);
        Self {
            scrim,
            spinner,
            title,
            detail,
            action,
            active: Rc::default(),
            shown: Rc::default(),
        }
    }

    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.scrim
    }

    pub(crate) fn show_attachment(&self, state: &AttachmentState) {
        match state {
            AttachmentState::Connecting => self.show("Connecting…", None, None),
            AttachmentState::Disconnected { cause, .. } => self.show(
                "Disconnected",
                Some(&format!(
                    "{}. Mimux reconnects automatically.",
                    sentence(&cause.to_string())
                )),
                Some(StatusAction::Retry),
            ),
            // A stop arrives from the shell once both workers stopped.
            AttachmentState::Attached | AttachmentState::Ended(_) => self.hide(),
        }
    }

    pub(crate) fn show_stop(&self, stop: &TabStop) {
        self.show(
            "Session stopped",
            Some(&stop_reason(stop)),
            Some(StatusAction::Reopen),
        );
    }

    fn show(&self, title: &str, detail: Option<&str>, action: Option<StatusAction>) {
        let connecting = detail.is_none() && action.is_none();
        self.spinner.set_visible(connecting);
        self.spinner.set_spinning(connecting);
        self.title.set_label(title);
        self.detail.set_label(detail.unwrap_or_default());
        self.detail.set_visible(detail.is_some());
        match action {
            Some(StatusAction::Retry) => {
                self.action.set_label("Retry now");
                self.action
                    .set_action_name(Some(TabAction::Retry.detailed()));
            }
            Some(StatusAction::Reopen) => {
                self.action.set_label("Reopen");
                self.action
                    .set_action_name(Some(TabAction::Reopen.detailed()));
            }
            None => {}
        }
        self.action.set_visible(action.is_some());
        self.active.set(true);
        self.update_visibility();
    }

    fn hide(&self) {
        self.spinner.set_spinning(false);
        self.active.set(false);
        self.update_visibility();
    }

    /// Only the shown tab's card covers the window's one terminal surface.
    pub(crate) fn set_shown(&self, shown: bool) {
        self.shown.set(shown);
        self.update_visibility();
    }

    fn update_visibility(&self) {
        let visible = self.active.get() && self.shown.get();
        if self.scrim.is_visible() != visible {
            self.scrim.set_visible(visible);
        }
    }
}

fn stop_reason(stop: &TabStop) -> String {
    match stop {
        TabStop::SessionEnded => "The session exited or its client detached.".to_owned(),
        TabStop::SessionMissing => "The session is not running.".to_owned(),
        TabStop::AttachFailed => "The server could not attach the session.".to_owned(),
        TabStop::TerminalFailed(message) => format!("The terminal failed: {message}."),
    }
}

/// Capitalizes an error message's first letter to start a sentence.
fn sentence(message: &str) -> String {
    let mut characters = message.chars();
    characters
        .next()
        .map(|first| first.to_uppercase().chain(characters).collect())
        .unwrap_or_default()
}
