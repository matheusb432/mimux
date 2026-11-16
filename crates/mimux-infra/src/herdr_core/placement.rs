//! Whether a new herdr-core terminal's shell runs in a systemd scope of its own in
//! `agents.slice`, where Harbor's herdr-core shell setting starts it, as tmux's `default-command`
//! places each pane.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use super::terminal_name::HerdrTerminalName;

/// Bounds the wait for the shell to enter its scope, which `systemd-run` creates before it starts
/// the shell.
const PLACEMENT_WAIT_MAX: Duration = Duration::from_secs(5);
const PLACEMENT_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Whether a `/proc/<pid>/cgroup` file names a scope of its own in `agents.slice`.
fn is_own_agents_scope(cgroup_file: &str) -> bool {
    cgroup_file
        .lines()
        .filter_map(|line| line.strip_prefix("0::"))
        .any(|path| {
            path.contains("/agents.slice/")
                && Path::new(path)
                    .extension()
                    .is_some_and(|unit_type| unit_type == "scope")
        })
}

/// Logs a warning, from a thread of its own, unless the program `pid` of `terminal` enters a
/// scope of its own in `agents.slice` within [`PLACEMENT_WAIT_MAX`].
pub(super) fn watch_terminal_placement(terminal: HerdrTerminalName, pid: u32) {
    let cgroup_path = format!("/proc/{pid}/cgroup");
    std::thread::spawn(move || {
        let deadline = Instant::now() + PLACEMENT_WAIT_MAX;
        loop {
            // A program that has already ended has no placement left to report.
            let Ok(cgroup_file) = std::fs::read_to_string(&cgroup_path) else {
                return;
            };
            if is_own_agents_scope(&cgroup_file) {
                return;
            }
            if Instant::now() >= deadline {
                tracing::warn!(
                    terminal = terminal.as_str(),
                    cgroup = cgroup_file.trim(),
                    "a herdr-core terminal runs outside a scope of its own in agents.slice; \
                     Harbor's herdr-core shell setting starts each shell in one"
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
    fn only_a_scope_in_agents_slice_is_the_terminal_s_own() {
        let user = "0::/user.slice/user-1000.slice/user@1000.service";

        assert!(is_own_agents_scope(&format!(
            "{user}/agents.slice/run-p7-i9.scope\n"
        )));
        assert!(!is_own_agents_scope(&format!(
            "{user}/agents.slice/hc-hold-a5d3.service\n"
        )));
        assert!(!is_own_agents_scope(&format!(
            "{user}/app.slice/run-p7-i9.scope\n"
        )));
        assert!(!is_own_agents_scope(
            "1:name=systemd:/user.slice/agents.slice/run-p7-i9.scope\n"
        ));
    }
}
