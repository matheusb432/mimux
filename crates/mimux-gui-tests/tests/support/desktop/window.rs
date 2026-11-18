//! The window shell that answers the fixture's task as the GTK main thread does, and the waits
//! that answer it until an outcome holds.

use std::time::Duration;

use mimux_gui::{
    server_link::ServerLink,
    window_shell::{RenderRequest, ShellCommand, TerminalNotices, WindowShell},
};
use tokio::sync::mpsc;

use crate::support::WAIT_MAX;

/// How often a wait rechecks terminal output, which reaches the window without a command.
pub const POLL_INTERVAL: Duration = Duration::from_millis(20);
/// How long the desktop and the terminals stay silent before the window counts as quiet.
const QUIET_DURATION: Duration = Duration::from_millis(500);
/// How long [`Window::until_nudged`] answers between nudges.
const NUDGE_INTERVAL: Duration = Duration::from_millis(200);

/// A window shell answering the desktop, as the GTK main thread would.
pub struct Window {
    pub shell: WindowShell,
    pub(super) commands: mpsc::Receiver<ShellCommand>,
    pub(super) notices: TerminalNotices,
}

impl Window {
    /// Shows what `link` last learned about reaching the server, as the window follows it.
    pub fn follow_reach(&mut self, link: &ServerLink) {
        let reach = link.reach().borrow().clone();
        self.shell.set_server_reach(reach);
    }

    /// Answers the desktop and the terminals until `reached` holds.
    pub async fn until(&mut self, what: &str, reached: impl Fn(&WindowShell) -> bool) {
        let result = tokio::time::timeout(WAIT_MAX, self.answer_until(&reached)).await;
        assert!(
            result.is_ok(),
            "the window never {what}: {:#?}\n{:#?}",
            self.shell.tab_row(),
            self.shell.palette_view()
        );
    }

    /// Answers the desktop and the terminals until `reached` holds, running `nudge` first and again
    /// whenever it has not held for [`NUDGE_INTERVAL`], for an outcome a nudge can miss while
    /// something it cannot observe is not ready yet.
    pub async fn until_nudged(
        &mut self,
        what: &str,
        reached: impl Fn(&WindowShell) -> bool,
        mut nudge: impl FnMut(),
    ) {
        let result = tokio::time::timeout(WAIT_MAX, async {
            while !reached(&self.shell) {
                nudge();
                let _ = tokio::time::timeout(NUDGE_INTERVAL, self.answer_until(&reached)).await;
            }
        })
        .await;
        assert!(
            result.is_ok(),
            "the window never {what}: {:#?}",
            self.shell.tab_row()
        );
    }

    /// Answers the desktop and the terminals until `reached` holds, however long that takes.
    async fn answer_until(&mut self, reached: &impl Fn(&WindowShell) -> bool) {
        while !reached(&self.shell) {
            self.step().await;
        }
    }

    /// Answers the desktop and the terminals while `work` runs.
    pub async fn during<T>(&mut self, work: impl Future<Output = T>) -> T {
        let result = tokio::time::timeout(WAIT_MAX, async {
            tokio::pin!(work);
            loop {
                tokio::select! {
                    output = &mut work => return output,
                    () = self.step() => {}
                }
            }
        })
        .await;
        assert!(
            result.is_ok(),
            "the work did not finish while the window ran"
        );
        result.unwrap()
    }

    /// Answers the desktop and the terminals until neither said anything for a while.
    pub async fn quiet(&mut self) {
        let result = tokio::time::timeout(WAIT_MAX, async {
            loop {
                tokio::select! {
                    Some(command) = self.commands.recv() => self.shell.handle(command),
                    Some(notice) = self.notices.next() => self.shell.terminal_notice(notice),
                    () = tokio::time::sleep(QUIET_DURATION) => return,
                }
            }
        })
        .await;
        assert!(result.is_ok(), "the window never quieted");
    }

    /// Answers the desktop and the terminals until the desktop asks the window to render, and
    /// returns that request unanswered, so the desktop waits on it.
    pub async fn hold_render(&mut self) -> RenderRequest {
        let held = tokio::time::timeout(WAIT_MAX, async {
            loop {
                tokio::select! {
                    Some(command) = self.commands.recv() => match command {
                        ShellCommand::Render(request) => return request,
                        command => self.shell.handle(command),
                    },
                    Some(notice) = self.notices.next() => self.shell.terminal_notice(notice),
                }
            }
        })
        .await;
        assert!(held.is_ok(), "the desktop never asked the window to render");
        held.unwrap()
    }

    async fn step(&mut self) {
        tokio::select! {
            Some(command) = self.commands.recv() => self.shell.handle(command),
            Some(notice) = self.notices.next() => self.shell.terminal_notice(notice),
            () = tokio::time::sleep(POLL_INTERVAL) => {}
        }
    }
}
