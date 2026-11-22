//! The Settings tab: opening it, running the settings picker on it, and keeping it stopped
//! with the reason when the picker cannot run or fails.

use std::{os::unix::process::ExitStatusExt as _, process::ExitStatus};

use super::{TabStop, WindowShell, tabs::NativeTabId};
use crate::tab_terminal::{ProgramTerminalOptions, TabTerminal, TabTerminalEnd};

impl WindowShell {
    /// Selects the Settings tab, first opening it after the session tabs, which starts the
    /// settings picker. Returns whether the Settings tab shows: a window without one, such as the
    /// quake, opens none.
    pub fn open_settings(&mut self) -> bool {
        if self.closing || self.launcher.settings.is_none() {
            return false;
        }
        let id = match self.tabs.settings() {
            Some(id) => id,
            None => match self.tabs.add_settings(self.retiring.len()) {
                Ok(id) => {
                    self.start_settings(id);
                    id
                }
                Err(error) => {
                    tracing::warn!(%error, "the Settings tab did not open");
                    return false;
                }
            },
        };
        self.select(id);
        true
    }

    /// Runs the settings picker for the Settings tab; a picker that cannot start leaves the tab
    /// stopped with the reason.
    fn start_settings(&mut self, id: NativeTabId) {
        let Some(program) = &self.launcher.settings else {
            return;
        };
        let started = program
            .command()
            .map_err(|error| error.to_string())
            .and_then(|command| {
                let options = ProgramTerminalOptions {
                    engine: self.launcher.engine,
                    defaults: self.launcher.defaults.clone(),
                    probe: None,
                };
                TabTerminal::start_program(&self.launcher.runtime, &command, options)
                    .map_err(|error| format!("`{command}` did not start: {error}"))
            })
            .map_err(|reason| {
                tracing::warn!(%reason, "the settings picker did not start");
                TabStop::SettingsFailed(reason)
            });
        self.adopt_terminal(id, started);
    }

    /// The picker quitting closes its tab; a failure keeps the tab, stopped with the reason.
    pub(super) fn settings_finished(&mut self, id: NativeTabId, end: &TabTerminalEnd) {
        let reason = match end {
            TabTerminalEnd::Closed => return,
            TabTerminalEnd::SessionEnded => {
                self.close(id);
                return;
            }
            TabTerminalEnd::ProgramFailed(status) => {
                format!("the settings picker {}", exit_description(*status))
            }
            TabTerminalEnd::TerminalFailed(error) => format!("the terminal failed: {error}"),
            // Only server streams reject a terminal.
            TabTerminalEnd::Rejected(_) => "the terminal was refused".to_owned(),
        };
        if let Some(runtime) = self.terminals.get_mut(&id) {
            runtime.stop = Some(TabStop::SettingsFailed(reason));
            self.after_selection();
        }
    }
}

/// How a failed program ended, such as `exited with status 2`.
fn exit_description(status: ExitStatus) -> String {
    match (status.code(), status.signal()) {
        (Some(code), _) => format!("exited with status {code}"),
        (None, Some(signal)) => format!("was stopped by signal {signal}"),
        (None, None) => format!("ended with {status}"),
    }
}
