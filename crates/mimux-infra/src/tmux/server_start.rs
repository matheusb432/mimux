//! Keeps a tmux server bootstrap outside the calling application service's cgroup.

use std::{ffi::OsStr, process::Command};

const SYSTEMD_RUN: &str = "systemd-run";

#[derive(Debug, Clone, Copy)]
pub(super) struct TmuxServerStart {
    use_systemd_user_scope: bool,
}

impl TmuxServerStart {
    pub(super) const fn production() -> Self {
        Self {
            use_systemd_user_scope: cfg!(target_os = "linux"),
        }
    }

    #[cfg(test)]
    pub(super) const fn direct() -> Self {
        Self {
            use_systemd_user_scope: false,
        }
    }

    pub(super) fn command(self, tmux: impl AsRef<OsStr>) -> Command {
        if self.use_systemd_user_scope {
            let mut command = Command::new(SYSTEMD_RUN);
            // Let systemd generate a unique unit so independent creators only contend on tmux's
            // socket and session identities.
            command.args([
                "--user",
                "--scope",
                "--quiet",
                "--collect",
                "--same-dir",
                "--description",
                "Mimux tmux server",
                "--",
            ]);
            command.arg(tmux);
            return command;
        }
        Command::new(tmux.as_ref())
    }
}
