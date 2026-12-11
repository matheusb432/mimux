//! Whether a new herdr-core terminal's shell runs in a systemd scope of its own in Mimux's
//! slice, where herdr-core's `shell` setting is expected to start it, as a tmux `default-command`
//! can place each pane.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use super::terminal_name::HerdrTerminalName;
use crate::multiplexer::server_start::SYSTEMD_SLICE;

/// Bounds the wait for the shell to enter its scope, which `systemd-run` creates before it starts
/// the shell.
const PLACEMENT_WAIT_MAX: Duration = Duration::from_secs(5);
const PLACEMENT_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Whether a `/proc/<pid>/cgroup` file names a scope of its own in [`SYSTEMD_SLICE`].
fn is_own_session_scope(cgroup_file: &str) -> bool {
    cgroup_file
        .lines()
        .filter_map(|line| line.strip_prefix("0::"))
        .map(Path::new)
        .any(|path| {
            path.components()
                .any(|component| component.as_os_str() == SYSTEMD_SLICE)
                && path
                    .extension()
                    .is_some_and(|unit_type| unit_type == "scope")
        })
}

/// Logs a warning, from a thread of its own, unless the program `pid` of `terminal` enters a
/// scope of its own in [`SYSTEMD_SLICE`] within [`PLACEMENT_WAIT_MAX`].
pub(super) fn watch_terminal_placement(terminal: HerdrTerminalName, pid: u32) {
    let cgroup_path = format!("/proc/{pid}/cgroup");
    std::thread::spawn(move || {
        let deadline = Instant::now() + PLACEMENT_WAIT_MAX;
        loop {
            // A program that has already ended has no placement left to report.
            let Ok(cgroup_file) = std::fs::read_to_string(&cgroup_path) else {
                return;
            };
            if is_own_session_scope(&cgroup_file) {
                return;
            }
            if Instant::now() >= deadline {
                tracing::warn!(
                    terminal = terminal.as_str(),
                    cgroup = cgroup_file.trim(),
                    "a herdr-core terminal runs outside a scope of its own in {SYSTEMD_SLICE}; \
                     herdr-core's `shell` setting places each shell in one when it starts the \
                     shell through `systemd-run --user --scope --slice={SYSTEMD_SLICE}`"
                );
                return;
            }
            std::thread::sleep(PLACEMENT_POLL_INTERVAL);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_scope_in_the_session_slice_is_the_terminal_s_own() {
        let user = "0::/user.slice/user-1000.slice/user@1000.service";

        assert!(is_own_session_scope(&format!(
            "{user}/mimux.slice/run-p7-i9.scope\n"
        )));
        assert!(!is_own_session_scope(&format!(
            "{user}/mimux.slice/hc-hold-a5d3.service\n"
        )));
        assert!(!is_own_session_scope(&format!(
            "{user}/app.slice/run-p7-i9.scope\n"
        )));
        assert!(!is_own_session_scope(&format!(
            "{user}/notmimux.slice/run-p7-i9.scope\n"
        )));
        assert!(!is_own_session_scope(
            "1:name=systemd:/user.slice/mimux.slice/run-p7-i9.scope\n"
        ));
    }
}
