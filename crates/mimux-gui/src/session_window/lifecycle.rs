//! Presenting, hiding, and closing the window, and whether it shows, followed from its toolkit
//! signals and its surface.

use std::{rc::Rc, time::Duration};

use futures_util::future::{FutureExt as _, LocalBoxFuture};
use gtk4::{gdk, glib, prelude::*};
use mimux_gui::{quake::list::QuakeListCommand, shell_bus, summon_context::SummonTab};
use mimux_models::ghostty::ActivationToken;

use super::{
    SessionWindow,
    visibility::{self, MonitorPresence},
};
use crate::{agents_column::ColumnChange, launch_timing::LaunchStep};

/// Bounds how long a closing window waits for its terminals' workers.
const RETIREMENT_DURATION_MAX: Duration = Duration::from_secs(3);

impl SessionWindow {
    /// Maps the window minimized, as a background start of the Ask window asks, so it sets up its
    /// renderer while GNOME keeps it off screen, and the first toggle only raises it.
    pub(crate) fn present_minimized(&self) {
        eprintln!("starting the window minimized in the background");
        self.window.minimize();
        self.window.present();
        self.launch_step(LaunchStep::Presented);
    }

    /// Shows the window with `token`. A quake or Ask window that already mapped asks Mimux Shell,
    /// which slides the quake in from its edge and raises the Ask window without a token, and
    /// presents itself only when no extension shows it, then checks whether the extension runs. A
    /// quake that shows itself for the first time checks too, since the extension docks its window
    /// without being asked.
    pub(crate) fn present(self: &Rc<Self>, token: Option<&ActivationToken>) {
        if !self.window.is_mapped() {
            self.present_window(token);
            if self.quake_bus.borrow().is_some() {
                self.check_shell();
            }
            return;
        }
        let Some(shown) = self.show_through_shell() else {
            self.present_window(token);
            return;
        };
        let session = Rc::downgrade(self);
        let token = token.cloned();
        glib::spawn_future_local(async move {
            let shown = shown.await;
            let Some(session) = session.upgrade() else {
                return;
            };
            if shown {
                session.clear_shell_absence_on_answer();
            } else {
                session.present_window(token.as_ref());
                session.check_shell();
            }
        });
    }

    /// Asks Mimux Shell to show the quake or the Ask window, resolving to whether it did; other
    /// windows have no such request.
    fn show_through_shell(&self) -> Option<LocalBoxFuture<'static, bool>> {
        if let Some(bus) = self.quake_bus.borrow().clone() {
            return Some(async move { bus.show_through_shell().await }.boxed_local());
        }
        if !self.role.raised_by_shell() {
            return None;
        }
        let application = self.window.application()?;
        let connection = application.dbus_connection()?;
        let id = application.application_id()?;
        Some(
            async move {
                shell_bus::show_window(&connection, &id, None)
                    .await
                    .inspect_err(|error| {
                        eprintln!(
                            "presenting the window itself, since Mimux Shell did not raise it: {error}"
                        );
                    })
                    .is_ok()
            }
            .boxed_local(),
        )
    }

    /// Presents the window itself with `token`, which the shell needs to give it focus.
    pub(super) fn present_window(&self, token: Option<&ActivationToken>) {
        if let Some(token) = token {
            self.window.set_startup_id(token.as_ref());
        }
        self.window.present();
        self.launch_step(LaunchStep::Presented);
    }

    /// Tears the shell down without reporting closes and destroys the window once every terminal
    /// retired, or after [`RETIREMENT_DURATION_MAX`].
    pub(crate) fn close(self: &Rc<Self>) {
        let started = {
            let mut shell = self.shell.borrow_mut();
            let started = !shell.is_closing();
            shell.teardown();
            started
        };
        if started {
            eprintln!("closing the window once its terminals stop");
            glib::timeout_add_local_once(
                RETIREMENT_DURATION_MAX,
                glib::clone!(
                    #[weak(rename_to = session)]
                    self,
                    move || session.retirement_deadline_passed()
                ),
            );
            self.refresh();
        }
        self.destroy_if_retired();
    }

    fn retirement_deadline_passed(&self) {
        eprintln!(
            "closing the window although some terminals did not stop within {} seconds",
            RETIREMENT_DURATION_MAX.as_secs()
        );
        self.window.destroy();
    }

    pub(super) fn destroy_if_retired(&self) {
        let retired = {
            let shell = self.shell.borrow();
            shell.is_closing() && shell.retired()
        };
        if retired {
            self.window.destroy();
        }
    }

    /// Hides the Ask window while it is active, as `mimux-gui ask toggle` asks; otherwise shows
    /// the conversation for `tab`, the tab the user viewed, and presents the window with `token`.
    /// Hiding minimizes rather than unmaps, which would tear the terminal's canvas down.
    pub(crate) fn toggle_ask(
        self: &Rc<Self>,
        tab: Option<SummonTab>,
        token: Option<&ActivationToken>,
    ) {
        if self.window.is_active() {
            eprintln!("hiding the window on toggle");
            self.window.minimize();
            return;
        }
        self.shell.borrow().summon(tab);
        self.present(token);
    }

    pub(super) fn connect_window(self: &Rc<Self>) {
        self.window.connect_close_request(glib::clone!(
            #[weak(rename_to = session)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |window| {
                // The Ask window's close button hides it, keeping its conversations and renderer
                // for the next summon; `mimux-gui ask stop` closes it through the quit action.
                if session.role.hides_on_close() {
                    eprintln!("hiding the window on its close button");
                    window.minimize();
                } else {
                    session.close();
                }
                glib::Propagation::Stop
            }
        ));
        self.window.connect_map(glib::clone!(
            #[weak(rename_to = session)]
            self,
            move |_| session.update_visibility()
        ));
        self.window.connect_unmap(glib::clone!(
            #[weak(rename_to = session)]
            self,
            move |_| session.update_visibility()
        ));
        self.window.connect_realize(glib::clone!(
            #[weak(rename_to = session)]
            self,
            move |_| session.follow_surface()
        ));
        self.window.connect_is_active_notify(glib::clone!(
            #[weak(rename_to = session)]
            self,
            move |window| {
                session
                    .shell
                    .borrow_mut()
                    .set_window_focused(window.is_active());
                session.publish_context();
                session.content.update_focus();
                session.column_changed(ColumnChange::Focus);
                // A quake hidden while its list showed comes back on its terminal.
                if !window.is_active() {
                    session.shell.borrow_mut().release_enter();
                    session.quake_command(QuakeListCommand::Close);
                }
            }
        ));
        self.connect_keys();
    }

    /// Minimizing changes the toplevel's state and the monitors the compositor shows the surface
    /// on, not the window's mapping.
    fn follow_surface(self: &Rc<Self>) {
        let Some(surface) = self.window.surface() else {
            return;
        };
        self.monitors.follow(&surface);
        let Ok(toplevel) = surface.downcast::<gdk::Toplevel>() else {
            return;
        };
        toplevel.connect_state_notify(glib::clone!(
            #[weak(rename_to = session)]
            self,
            move |toplevel| {
                tracing::debug!(state = ?toplevel.state(), "window toplevel state changed");
                session.update_visibility();
            }
        ));
    }

    pub(super) fn monitors_changed(&self, presence: MonitorPresence) {
        tracing::debug!(?presence, "window monitor presence changed");
        self.update_visibility();
    }

    /// The shell shows no terminal while the window is hidden, as [`visibility::window_shown`]
    /// decides.
    fn update_visibility(&self) {
        let state = self
            .window
            .surface()
            .and_downcast::<gdk::Toplevel>()
            .map_or(gdk::ToplevelState::empty(), |toplevel| toplevel.state());
        let visible =
            visibility::window_shown(self.window.is_mapped(), state, self.monitors.presence());
        self.content.set_window_shown(visible);
        self.shell.borrow_mut().set_window_visible(visible);
        self.refresh();
    }
}
