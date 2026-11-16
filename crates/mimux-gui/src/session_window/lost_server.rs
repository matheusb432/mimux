//! The lost-server panel's retry and service start.

use std::rc::{Rc, Weak};

use gtk4::{gio, glib};

use super::SessionWindow;
use crate::{
    lost_server_panel::{LostServerCommand, LostServerHandler, StartState},
    server_start::{self, ServerStart},
};

impl SessionWindow {
    fn lost_server_command(self: &Rc<Self>, command: LostServerCommand) {
        match command {
            LostServerCommand::RetryNow => self.retry_server(),
            LostServerCommand::StartServer => {
                self.content.show_server_start(&StartState::Starting);
                glib::spawn_future_local(start_server(Rc::downgrade(self)));
            }
        }
    }

    fn server_start_ended(&self, start: &ServerStart) {
        self.content
            .show_server_start(&StartState::Ended(start.notice()));
        if start.retries() {
            self.retry_server();
        }
    }

    /// Tries the server and every disconnected tab terminal again without waiting out backoff.
    fn retry_server(&self) {
        self.server_link.retry_now();
        self.shell.borrow().retry_terminals();
    }
}

pub(super) fn lost_server_handler(session: Weak<SessionWindow>) -> LostServerHandler {
    Rc::new(move |command| {
        if let Some(session) = session.upgrade() {
            session.lost_server_command(command);
        }
    })
}

/// Starts the registered service off the main thread, as `mimux up` does, and reports how that
/// ended to the panel.
async fn start_server(session: Weak<SessionWindow>) {
    let start = gio::spawn_blocking(server_start::start_service)
        .await
        .unwrap_or_else(|_| ServerStart::Failed("the start request panicked".to_owned()));
    if let Some(session) = session.upgrade() {
        session.server_start_ended(&start);
    }
}
