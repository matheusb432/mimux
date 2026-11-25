//! What the window follows from outside the toolkit: the desktop's commands and the terminals'
//! notices in [`batches`](super::batches), the desktop task's end, the server's reach, and the
//! Agents panel's clock.

use std::{
    ops::ControlFlow,
    rc::{Rc, Weak},
    time::Duration,
};

use gtk4::glib;
use mimux_gui::{
    server_link::ServerReach,
    window_shell::{ShellCommand, TerminalNotice, TerminalNotices},
};
use tokio::sync::{mpsc, watch};

use super::{SessionWindow, batches};

/// How often an open Agents panel redraws its elapsed times, which count minutes.
const AGENTS_REDRAW_INTERVAL: Duration = Duration::from_secs(15);

impl SessionWindow {
    /// Follows the desktop's commands, the terminals' notices, the desktop task, the server's
    /// reach, and the Agents panel's clock.
    pub(super) fn follow_desktop(
        self: &Rc<Self>,
        commands: mpsc::Receiver<ShellCommand>,
        notices: TerminalNotices,
        desktop: tokio::task::JoinHandle<anyhow::Result<()>>,
    ) {
        spawn_command_loop(Rc::downgrade(self), commands);
        spawn_notice_loop(Rc::downgrade(self), notices);
        spawn_desktop_watch(Rc::downgrade(self), desktop);
        spawn_server_watch(Rc::downgrade(self), self.server_link.reach());
        if self.agents.is_some() || self.inbox.is_some() {
            spawn_agents_redraw(Rc::downgrade(self));
        }
    }

    fn handle_commands(&self, commands: impl IntoIterator<Item = ShellCommand>) {
        {
            let mut shell = self.shell.borrow_mut();
            for command in commands {
                shell.handle(command);
            }
        }
        self.refresh();
    }

    /// Applies terminal notices, which also finish a closing window once its terminals retired.
    fn handle_notices(&self, notices: impl IntoIterator<Item = TerminalNotice>) {
        {
            let mut shell = self.shell.borrow_mut();
            for notice in notices {
                shell.terminal_notice(notice);
            }
        }
        self.refresh();
        self.destroy_if_retired();
    }
}

/// Applies desktop commands as they arrive, a bounded batch per redraw.
fn spawn_command_loop(session: Weak<SessionWindow>, mut commands: mpsc::Receiver<ShellCommand>) {
    glib::spawn_future_local(batches::follow_in_batches(
        async move |batch, limit| commands.recv_many(batch, limit).await,
        move |batch| {
            let Some(session) = session.upgrade() else {
                return ControlFlow::Break(());
            };
            batches::apply_unless_panicking("desktop commands", || {
                session.handle_commands(batch);
            });
            ControlFlow::Continue(())
        },
    ));
}

/// Applies terminal notices as they arrive, a bounded batch per redraw.
fn spawn_notice_loop(session: Weak<SessionWindow>, mut notices: TerminalNotices) {
    glib::spawn_future_local(batches::follow_in_batches(
        async move |batch, limit| notices.next_batch(batch, limit).await,
        move |batch| {
            let Some(session) = session.upgrade() else {
                return ControlFlow::Break(());
            };
            batches::apply_unless_panicking("terminal notices", || {
                session.handle_notices(batch);
            });
            ControlFlow::Continue(())
        },
    ));
}

/// Follows whether the window reaches its server.
fn spawn_server_watch(session: Weak<SessionWindow>, mut reach: watch::Receiver<ServerReach>) {
    glib::spawn_future_local(async move {
        loop {
            let current = reach.borrow_and_update().clone();
            let Some(session) = session.upgrade() else {
                return;
            };
            session.shell.borrow_mut().set_server_reach(current);
            session.refresh();
            drop(session);
            if reach.changed().await.is_err() {
                return;
            }
        }
    });
}

/// Redraws an open Agents panel's and needs-you sheet's elapsed times and an open Branches panel's
/// expiring push outcomes while the window lives, and reads the usage account choices again in
/// case their file monitor missed a change.
fn spawn_agents_redraw(session: Weak<SessionWindow>) {
    glib::timeout_add_local(AGENTS_REDRAW_INTERVAL, move || {
        let Some(session) = session.upgrade() else {
            return glib::ControlFlow::Break;
        };
        session.refresh_agents();
        session.refresh_branches();
        glib::ControlFlow::Continue
    });
}

/// Closes the window when the desktop stops before it.
fn spawn_desktop_watch(
    session: Weak<SessionWindow>,
    desktop: tokio::task::JoinHandle<anyhow::Result<()>>,
) {
    glib::spawn_future_local(async move {
        let outcome = desktop.await;
        let Some(session) = session.upgrade() else {
            return;
        };
        session.shell.borrow_mut().desktop_stopped();
        match outcome {
            Ok(Ok(())) if session.shell.borrow().is_closing() => {
                session.destroy_if_retired();
                return;
            }
            Ok(Ok(())) => eprintln!("the desktop stopped while the window was open"),
            Ok(Err(error)) => eprintln!("the desktop failed: {error:#}"),
            Err(error) => eprintln!("the desktop task ended abnormally: {error}"),
        }
        session.close();
    });
}
