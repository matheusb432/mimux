//! Saying, once a launch, what the quake or the Ask window lacks while Mimux Shell does not answer
//! it; [the notices](crate::shell_absence) say what each window lacks on which desktop.

use std::{cell::Cell, rc::Rc};

use gtk4::{glib, prelude::*};
use mimux_gui::shell_bus;

use super::SessionWindow;
use crate::{
    once_timer::OnceTimer,
    shell_absence::{DesktopShell, SHELL_ABSENCE_NOTICE_DURATION, shell_absence_notice},
};

/// Whether the window said what it lacks without Mimux Shell, and the notice while it shows.
pub(super) struct ShellAbsence {
    desktop: DesktopShell,
    said: Cell<bool>,
    shown: Cell<Option<&'static str>>,
    expiry: OnceTimer,
}

impl ShellAbsence {
    pub(super) fn new() -> Self {
        Self {
            desktop: DesktopShell::current(),
            said: Cell::new(false),
            shown: Cell::new(None),
            expiry: OnceTimer::default(),
        }
    }

    /// The notice the window shows over its terminal, until it expires.
    pub(super) fn shown(&self) -> Option<&'static str> {
        self.shown.get()
    }
}

impl SessionWindow {
    /// Probes whether Mimux Shell runs and says what the window lacks when it does not, unless the
    /// window said so this launch or lacks nothing on this desktop. A failed `Show` alone does not
    /// say it, since a running extension also fails one past its timeout or when it is too old to
    /// raise this window.
    pub(super) fn check_shell(self: &Rc<Self>) {
        let absence = &self.shell_absence;
        if absence.said.get() || shell_absence_notice(self.role, absence.desktop).is_none() {
            return;
        }
        let Some(connection) = self
            .window
            .application()
            .and_then(|application| application.dbus_connection())
        else {
            return;
        };
        let session = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            if let Err(error) = shell_bus::probe_shell(&connection).await
                && let Some(session) = session.upgrade()
            {
                session.say_shell_absent(&error);
            }
        });
    }

    /// Says what the window lacks without Mimux Shell, the first time this launch, in its log with
    /// `error`, why the probe failed, and over its terminal for [`SHELL_ABSENCE_NOTICE_DURATION`].
    fn say_shell_absent(self: &Rc<Self>, error: &glib::Error) {
        let absence = &self.shell_absence;
        let Some(notice) = shell_absence_notice(self.role, absence.desktop) else {
            return;
        };
        if absence.said.replace(true) {
            return;
        }
        tracing::warn!(%error, "{notice}");
        absence.shown.set(Some(notice));
        absence.expiry.start(
            SHELL_ABSENCE_NOTICE_DURATION,
            glib::clone!(
                #[weak(rename_to = session)]
                self,
                move || session.clear_shell_absence()
            ),
        );
        self.refresh();
    }

    /// Clears the notice that Mimux Shell does not run once it answers, as one that loaded after
    /// the window started does.
    pub(super) fn clear_shell_absence_on_answer(&self) {
        if self.shell_absence.shown().is_some() {
            self.shell_absence.expiry.cancel();
            self.clear_shell_absence();
        }
    }

    fn clear_shell_absence(&self) {
        self.shell_absence.shown.set(None);
        self.refresh();
    }
}
