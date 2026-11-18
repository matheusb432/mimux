//! Whether a process a harness's record names still runs, and what its environment says of
//! where it runs.

use mimux_models::agents::AgentProcessLiveness;

/// A process a harness's record names: its pid and, when the record says, when it started, in
/// clock ticks after boot as `/proc/<pid>/stat` writes it, which tells a reused pid apart.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AgentProcess {
    pub pid: u32,
    pub start_ticks: Option<u64>,
}

/// The variables a Claude Code process's hooks report it by, as its environment holds them.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ClaudeProcessEnvironment {
    pub claude_config_dir: Option<String>,
    pub tmux: Option<String>,
    /// The address of the herdr-core terminal it runs in, such as `t7`.
    pub hc_terminal_id: Option<String>,
    /// The socket of that terminal's core.
    pub hc_terminal_socket: Option<String>,
}

/// Bounds the environment read from one process.
#[cfg(target_os = "linux")]
const PROCESS_ENVIRONMENT_BYTES_MAX: u64 = 1 << 20;
/// `starttime`'s place among the fields of `/proc/<pid>/stat` that follow the command.
#[cfg(target_os = "linux")]
const STAT_START_TICKS_FIELD: usize = 19;

/// Whether `process` runs: gone once its pid is not there, is a zombie, or started at another
/// time than its record says; unknown when its state cannot be read.
#[cfg(target_os = "linux")]
#[must_use]
pub fn process_liveness(process: AgentProcess) -> AgentProcessLiveness {
    let stat = match std::fs::read_to_string(format!("/proc/{}/stat", process.pid)) {
        Ok(stat) => stat,
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                || error.raw_os_error() == Some(libc::ESRCH) =>
        {
            return AgentProcessLiveness::Gone;
        }
        Err(_) => return AgentProcessLiveness::Unknown,
    };
    // The command may hold spaces and parentheses, so the fields start after its last `)`.
    let Some((_, fields)) = stat.rsplit_once(')') else {
        return AgentProcessLiveness::Unknown;
    };
    let fields: Vec<&str> = fields.split_whitespace().collect();
    let Some(state) = fields.first() else {
        return AgentProcessLiveness::Unknown;
    };
    if matches!(*state, "Z" | "X" | "x") {
        return AgentProcessLiveness::Gone;
    }
    let started = fields
        .get(STAT_START_TICKS_FIELD)
        .and_then(|ticks| ticks.parse::<u64>().ok());
    match (process.start_ticks, started) {
        (Some(recorded), Some(started)) if recorded != started => AgentProcessLiveness::Gone,
        _ => AgentProcessLiveness::Running,
    }
}

#[cfg(not(target_os = "linux"))]
#[must_use]
pub fn process_liveness(_process: AgentProcess) -> AgentProcessLiveness {
    AgentProcessLiveness::Unknown
}

/// The environment of process `pid`, or `None` when it cannot be read.
#[cfg(target_os = "linux")]
#[must_use]
pub fn claude_process_environment(pid: u32) -> Option<ClaudeProcessEnvironment> {
    use std::io::Read as _;

    let mut bytes = Vec::new();
    std::fs::File::open(format!("/proc/{pid}/environ"))
        .ok()?
        .take(PROCESS_ENVIRONMENT_BYTES_MAX)
        .read_to_end(&mut bytes)
        .ok()?;
    let mut environment = ClaudeProcessEnvironment::default();
    for entry in bytes.split(|byte| *byte == 0) {
        let Some((name, value)) = std::str::from_utf8(entry)
            .ok()
            .and_then(|entry| entry.split_once('='))
        else {
            continue;
        };
        let slot = match name {
            "CLAUDE_CONFIG_DIR" => &mut environment.claude_config_dir,
            "TMUX" => &mut environment.tmux,
            "HC_TERMINAL_ID" => &mut environment.hc_terminal_id,
            "HC_TERMINAL_SOCKET" => &mut environment.hc_terminal_socket,
            _ => continue,
        };
        *slot = Some(value.to_owned());
    }
    Some(environment)
}

#[cfg(not(target_os = "linux"))]
#[must_use]
pub fn claude_process_environment(_pid: u32) -> Option<ClaudeProcessEnvironment> {
    None
}

#[cfg(all(test, target_os = "linux"))]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use std::{
        process::{Command, Stdio},
        time::{Duration, Instant},
    };

    use super::*;

    fn start_ticks(pid: u32) -> u64 {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let (_, fields) = stat.rsplit_once(')').unwrap();
        fields
            .split_whitespace()
            .nth(STAT_START_TICKS_FIELD)
            .unwrap()
            .parse()
            .unwrap()
    }

    /// Waits until `pid` runs `command`: until the fork execs, it holds its parent's environment.
    fn wait_for_exec(pid: u32, command: &str) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
            if comm.trim_end() == command {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "process {pid} did not exec {command} within 5 s; its command is {comm:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_running_process_runs_until_it_exits_or_its_pid_names_another_start() {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id();
        let started = start_ticks(pid);
        let running = |start_ticks| process_liveness(AgentProcess { pid, start_ticks });
        assert_eq!(running(None), AgentProcessLiveness::Running);
        assert_eq!(running(Some(started)), AgentProcessLiveness::Running);
        assert_eq!(running(Some(started + 1)), AgentProcessLiveness::Gone);

        child.kill().unwrap();
        // Unreaped, it lingers as a zombie, which no longer runs.
        let deadline = Instant::now() + Duration::from_secs(5);
        while running(None) != AgentProcessLiveness::Gone {
            assert!(Instant::now() < deadline, "the killed child still runs");
            std::thread::sleep(Duration::from_millis(10));
        }
        child.wait().unwrap();
        assert_eq!(running(Some(started)), AgentProcessLiveness::Gone);
    }

    #[test]
    fn a_process_environment_names_its_claude_home_and_multiplexer_terminals() {
        let mut child = Command::new("sleep")
            .arg("30")
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("CLAUDE_CONFIG_DIR", "/home/ana/.claude-work")
            .env("TMUX", "/tmp/tmux-1000/default,7212,0")
            .env("HC_TERMINAL_ID", "t7")
            .env(
                "HC_TERMINAL_SOCKET",
                "/run/user/1000/herdr-core/default.sock",
            )
            .env("HOME", "/home/ana")
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        wait_for_exec(child.id(), "sleep");
        let environment = claude_process_environment(child.id());
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(
            environment,
            Some(ClaudeProcessEnvironment {
                claude_config_dir: Some("/home/ana/.claude-work".to_owned()),
                tmux: Some("/tmp/tmux-1000/default,7212,0".to_owned()),
                hc_terminal_id: Some("t7".to_owned()),
                hc_terminal_socket: Some("/run/user/1000/herdr-core/default.sock".to_owned()),
            })
        );
    }
}
