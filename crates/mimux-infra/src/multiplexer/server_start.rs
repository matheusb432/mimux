//! Keeps a multiplexer server bootstrap outside the calling application service's cgroup.

use std::{ffi::OsStr, process::Command};

const SYSTEMD_RUN: &str = "systemd-run";

#[derive(Debug, Clone, Copy)]
pub(crate) struct MultiplexerServerStart {
    use_systemd_user_scope: bool,
}

impl MultiplexerServerStart {
    pub(crate) const fn production() -> Self {
        Self {
            use_systemd_user_scope: cfg!(target_os = "linux"),
        }
    }

    #[cfg(test)]
    pub(crate) const fn direct() -> Self {
        Self {
            use_systemd_user_scope: false,
        }
    }

    /// Builds a command whose multiplexer server, if it starts one, outlives the Mimux service.
    pub(crate) fn command(self, driver: &'static str, executable: impl AsRef<OsStr>) -> Command {
        if self.use_systemd_user_scope {
            let mut command = Command::new(SYSTEMD_RUN);
            // Let systemd generate a unique unit so independent creators only contend on the
            // multiplexer's socket and session identities.
            command.args([
                "--user",
                "--scope",
                "--quiet",
                "--collect",
                "--same-dir",
                // A pane's OOM kill must not terminate every session sharing the server scope.
                "--property=OOMPolicy=continue",
                // Harbor's agents.slice lets systemd-oomd kill a scope under it, and its pane
                // scopes ask to be avoided, which would leave the server first in line.
                "--property=ManagedOOMPreference=omit",
                // Harbor's agents.slice keeps agent sessions and their builds behind the desktop
                // for CPU and memory; without that unit, systemd creates the slice with defaults.
                "--slice=agents.slice",
                "--description",
                &format!("Mimux {driver} server"),
                "--",
            ]);
            command.arg(executable);
            return command;
        }
        Command::new(executable.as_ref())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::MultiplexerServerStart;

    #[test]
    fn production_start_runs_in_an_unnamed_systemd_user_scope() {
        let command = MultiplexerServerStart::production().command("tmux", "tmux");

        assert_eq!(command.get_program(), "systemd-run");
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            [
                "--user",
                "--scope",
                "--quiet",
                "--collect",
                "--same-dir",
                "--property=OOMPolicy=continue",
                "--property=ManagedOOMPreference=omit",
                "--slice=agents.slice",
                "--description",
                "Mimux tmux server",
                "--",
                "tmux",
            ]
        );
    }
}
