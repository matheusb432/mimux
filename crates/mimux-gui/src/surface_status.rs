//! The card over a terminal surface whose terminal is not attached: connecting, disconnected with
//! a retry, or stopped with a reopen. The lost-server panel replaces it while the server is lost.

use std::{cell::Cell, rc::Rc};

use gtk4::prelude::*;
use mimux_gui::{
    tab_terminal::{AttachError, AttachmentState},
    window_shell::{
        TabStop,
        status_card::{DesktopClock, StatusCardAction, host_unavailable_card},
        tabs::NativeTabId,
    },
};

use crate::{
    motion::Motion, sentence::capitalized, tab_actions::TabAction, window_view::SurfaceWake,
};

#[derive(Clone)]
pub(crate) struct SurfaceStatus {
    scrim: gtk4::Box,
    /// Fades the scrim while the card rises.
    motion: Motion,
    spinner: gtk4::Spinner,
    title: gtk4::Label,
    detail: gtk4::Label,
    action: gtk4::Button,
    /// Offers the tab's project on this machine while the tab's host is away.
    project_here: gtk4::Button,
    /// Wakes the tab's host while the card names a host this computer can wake.
    wake: gtk4::Button,
    /// How waking the tab's host goes, or why this computer cannot wake it.
    wake_status: gtk4::Label,
    /// Whether the card names a host that is away.
    host_away: Rc<Cell<bool>>,
    /// Whether the card names a host that does not answer, whose Wake it may offer.
    host_unavailable: Rc<Cell<bool>>,
    /// Whether the terminal needs the card.
    active: Rc<Cell<bool>>,
    /// Whether its tab is the shown one.
    shown: Rc<Cell<bool>>,
    /// Whether the window lost its server, whose panel then shows instead.
    server_lost: Rc<Cell<bool>>,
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
        let project_here = gtk4::Button::builder()
            .halign(gtk4::Align::Center)
            .action_name(TabAction::OpenProjectHere.detailed())
            .action_target(&id.get().to_variant())
            .css_classes(["pill", "flat", "surface-status-other"])
            .visible(false)
            .build();
        let wake = gtk4::Button::builder()
            .halign(gtk4::Align::Center)
            .action_name(TabAction::WakeHost.detailed())
            .action_target(&id.get().to_variant())
            .css_classes(["pill"])
            .visible(false)
            .build();
        let wake_status = gtk4::Label::builder()
            .wrap(true)
            .justify(gtk4::Justification::Center)
            .max_width_chars(48)
            .css_classes(["surface-status-detail"])
            .visible(false)
            .build();
        let actions = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .halign(gtk4::Align::Center)
            .build();
        actions.append(&wake);
        actions.append(&action);
        actions.append(&project_here);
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
        card.append(&actions);
        card.append(&wake_status);
        let scrim = gtk4::Box::builder().css_classes(["surface-status"]).build();
        let motion = Motion::rising_within(&scrim, &card);
        scrim.append(motion.widget());
        Self {
            scrim,
            motion,
            spinner,
            title,
            detail,
            action,
            project_here,
            wake,
            wake_status,
            host_away: Rc::default(),
            host_unavailable: Rc::default(),
            active: Rc::default(),
            shown: Rc::default(),
            server_lost: Rc::default(),
        }
    }

    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.scrim
    }

    pub(crate) fn show_attachment(&self, state: &AttachmentState) {
        match state {
            AttachmentState::Connecting | AttachmentState::Paused => {
                self.show("Connecting…", None, None);
            }
            AttachmentState::Disconnected { cause, .. } => {
                if let AttachError::HostUnavailable(unavailable) = cause.as_ref() {
                    let (title, detail) =
                        host_unavailable_card(unavailable, &jiff::Zoned::now(), desktop_clock());
                    self.show(&title, Some(&detail), Some(StatusCardAction::Retry));
                    self.host_away.set(unavailable.cause().is_away());
                    self.host_unavailable.set(true);
                    self.update_project_here();
                    self.update_wake();
                    return;
                }
                self.show(
                    "Disconnected",
                    Some(&format!(
                        "{}. Mimux reconnects automatically.",
                        capitalized(&cause.to_string())
                    )),
                    Some(StatusCardAction::Retry),
                );
            }
            // A stop arrives from the shell once both workers stopped.
            AttachmentState::Attached | AttachmentState::Ended(_) => self.hide(),
        }
    }

    pub(crate) fn show_stop(&self, stop: &TabStop) {
        let title = match stop {
            TabStop::SettingsFailed(_) => "Settings stopped",
            TabStop::LocalShellFailed(_) => "Local shell stopped",
            _ => "Session stopped",
        };
        self.show(
            title,
            Some(&stop_reason(stop)),
            Some(StatusCardAction::Reopen),
        );
    }

    fn show(&self, title: &str, detail: Option<&str>, action: Option<StatusCardAction>) {
        let connecting = detail.is_none() && action.is_none();
        self.spinner.set_visible(connecting);
        self.spinner.set_spinning(connecting);
        self.title.set_label(title);
        self.detail.set_label(detail.unwrap_or_default());
        self.detail.set_visible(detail.is_some());
        match action {
            Some(StatusCardAction::Retry) => {
                self.action.set_label("Retry now");
                self.action
                    .set_action_name(Some(TabAction::Retry.detailed()));
            }
            Some(StatusCardAction::Reopen) => {
                self.action.set_label("Reopen");
                self.action
                    .set_action_name(Some(TabAction::Reopen.detailed()));
            }
            None => {}
        }
        self.action.set_visible(action.is_some());
        self.host_away.set(false);
        self.host_unavailable.set(false);
        self.update_project_here();
        self.update_wake();
        self.active.set(true);
        self.update_visibility();
    }

    fn hide(&self) {
        self.spinner.set_spinning(false);
        self.active.set(false);
        self.update_visibility();
    }

    /// Offers the tab's project on this machine under `label`, such as "Open cove on gus", while
    /// the card names a host that is away; nothing without one.
    pub(crate) fn offer_project_here(&self, label: Option<&str>) {
        self.project_here.set_label(label.unwrap_or_default());
        self.update_project_here();
    }

    fn update_project_here(&self) {
        self.project_here.set_visible(
            self.host_away.get()
                && self
                    .project_here
                    .label()
                    .is_some_and(|label| !label.is_empty()),
        );
    }

    /// Offers to wake the tab's host as `wake` says, while the card names a host that does not
    /// answer; nothing without one.
    pub(crate) fn offer_wake(&self, wake: Option<&SurfaceWake>) {
        let wake = wake.cloned().unwrap_or_default();
        self.wake
            .set_label(wake.button.as_deref().unwrap_or_default());
        self.wake.set_sensitive(!wake.waking);
        self.wake_status
            .set_label(wake.status.as_deref().unwrap_or_default());
        self.update_wake();
    }

    fn update_wake(&self) {
        let unavailable = self.host_unavailable.get();
        let labeled = self.wake.label().is_some_and(|label| !label.is_empty());
        self.wake.set_visible(unavailable && labeled);
        self.wake_status
            .set_visible(unavailable && !self.wake_status.label().is_empty());
    }

    /// Only the shown tab's card covers the window's one terminal surface.
    pub(crate) fn set_shown(&self, shown: bool) {
        self.shown.set(shown);
        self.update_visibility();
    }

    pub(crate) fn set_server_lost(&self, lost: bool) {
        self.server_lost.set(lost);
        self.update_visibility();
    }

    fn update_visibility(&self) {
        let visible = self.active.get() && self.shown.get() && !self.server_lost.get();
        if visible {
            self.motion.open();
        } else {
            self.motion.close();
        }
    }
}

/// The clock GNOME's interface settings choose, where they are installed, else 24 hours.
fn desktop_clock() -> DesktopClock {
    const SCHEMA: &str = "org.gnome.desktop.interface";
    let installed = gtk4::gio::SettingsSchemaSource::default()
        .and_then(|source| source.lookup(SCHEMA, true))
        .is_some_and(|schema| schema.has_key("clock-format"));
    // Creating settings for a schema that is not installed aborts the process.
    if installed && gtk4::gio::Settings::new(SCHEMA).string("clock-format") == "12h" {
        DesktopClock::TwelveHour
    } else {
        DesktopClock::TwentyFourHour
    }
}

fn stop_reason(stop: &TabStop) -> String {
    match stop {
        TabStop::SessionEnded => "The session exited or its client detached.".to_owned(),
        TabStop::SessionMissing => "The session is not running.".to_owned(),
        TabStop::AttachFailed => "The server could not attach the session.".to_owned(),
        TabStop::TerminalFailed(message) => format!("The terminal failed: {message}."),
        TabStop::SettingsFailed(message) | TabStop::LocalShellFailed(message) => {
            format!("{}.", capitalized(message))
        }
    }
}
