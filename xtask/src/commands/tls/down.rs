// migrates scripts/caddy-down.sh
use std::path::Path;

use anyhow::{Result, bail};

/// Result of attempting a graceful `caddy stop`.
pub enum StopResult {
    /// caddy stop succeeded.
    Stopped,
    /// caddy stop failed with "connection refused" — Caddy was not running.
    NotRunning,
    /// caddy stop failed with an unexpected error (stderr content).
    Error(String),
}

/// Try to stop Caddy gracefully via `caddy stop`.
///
/// `run_caddy_stop`: given the caddy exe path, attempts `caddy stop` and returns its combined
/// output. Returns `Ok(StopResult)`.
pub fn graceful_stop(
    caddy_exe: &str,
    run_caddy_stop: &dyn Fn(&str) -> Result<(bool, String)>,
) -> Result<StopResult> {
    let (success, output) = run_caddy_stop(caddy_exe)?;
    if success {
        return Ok(StopResult::Stopped);
    }
    let lower = output.to_lowercase();
    if lower.contains("connection refused") || lower.contains("connect: connection refused") {
        Ok(StopResult::NotRunning)
    } else {
        Ok(StopResult::Error(output))
    }
}

/// Determine if a PID refers to the `caddy` process.
///
/// `read_comm`: given a pid, returns the process command name (reads `/proc/<pid>/comm`).
pub fn pid_is_caddy(pid: u32, read_comm: &dyn Fn(u32) -> Option<String>) -> bool {
    read_comm(pid).as_deref() == Some("caddy")
}

/// Kill a PID with SIGTERM, wait up to `timeout_ms` ms, then SIGKILL if still alive.
///
/// All signal/wait operations are injected for unit-test isolation:
/// - `send_sigterm`: send SIGTERM to pid.
/// - `is_alive`: returns true if the pid is still alive.
/// - `send_sigkill`: send SIGKILL to pid.
/// - `sleep_ms`: sleep for ms milliseconds.
pub fn kill_with_fallback(
    pid: u32,
    timeout_ms: u64,
    send_sigterm: &dyn Fn(u32),
    is_alive: &dyn Fn(u32) -> bool,
    send_sigkill: &dyn Fn(u32),
    sleep_ms: &dyn Fn(u64),
) {
    send_sigterm(pid);
    let step_ms = 200u64;
    let steps = timeout_ms / step_ms;
    for _ in 0..steps {
        if !is_alive(pid) {
            return;
        }
        sleep_ms(step_ms);
    }
    if is_alive(pid) {
        send_sigkill(pid);
    }
}

/// Full `caddy down` verb logic with injected I/O.
// Many parameters are necessary: each is a distinct I/O seam required for unit-test isolation
// (real process signals and pidfile ops cannot be faked without injection).
#[allow(clippy::too_many_arguments)]
pub fn run_down(
    root: &Path,
    resolve_caddy: &dyn Fn(&Path) -> Option<String>,
    run_caddy_stop: &dyn Fn(&str) -> Result<(bool, String)>,
    read_comm: &dyn Fn(u32) -> Option<String>,
    read_pidfile: &dyn Fn(&Path) -> Option<String>,
    remove_pidfile: &dyn Fn(&Path),
    send_sigterm: &dyn Fn(u32),
    is_alive: &dyn Fn(u32) -> bool,
    send_sigkill: &dyn Fn(u32),
    sleep_ms: &dyn Fn(u64),
) -> Result<()> {
    let exe = resolve_caddy(root)
        .ok_or_else(|| anyhow::anyhow!("caddy not built - run 'just build-caddy' first."))?;

    let pidfile = root.join(".run").join("caddy.pid");

    match graceful_stop(&exe, run_caddy_stop)? {
        StopResult::Stopped => {
            remove_pidfile(&pidfile);
            println!("Caddy stopped.");
            return Ok(());
        }
        StopResult::NotRunning => {
            // Fall through to pidfile path
        }
        StopResult::Error(msg) => {
            eprint!("{msg}");
            bail!("caddy stop failed");
        }
    }

    // Graceful stop reported connection refused — fall back to pidfile
    let pid_str = read_pidfile(&pidfile).unwrap_or_default();
    let pid: Option<u32> = pid_str.trim().parse().ok();

    let Some(pid) = pid else {
        println!("Caddy is not running.");
        remove_pidfile(&pidfile);
        return Ok(());
    };

    if !pid_is_caddy(pid, read_comm) {
        println!("Caddy is not running.");
        remove_pidfile(&pidfile);
        return Ok(());
    }

    kill_with_fallback(pid, 5000, send_sigterm, is_alive, send_sigkill, sleep_ms);
    remove_pidfile(&pidfile);
    println!("Caddy stopped.");
    Ok(())
}

/// Production entry point.
pub fn exec(root: &Path) -> Result<()> {
    run_down(
        root,
        &|r| {
            crate::caddy::resolve_caddy_exe(r, &|t| {
                which::which(t)
                    .ok()
                    .map(|p| p.to_string_lossy().into_owned())
            })
        },
        &|exe| {
            let out = std::process::Command::new(exe).arg("stop").output()?;
            let combined = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            Ok((out.status.success(), combined))
        },
        &|pid| {
            std::fs::read_to_string(format!("/proc/{pid}/comm"))
                .ok()
                .map(|s| s.trim().to_owned())
        },
        &|pidfile| std::fs::read_to_string(pidfile).ok(),
        &|pidfile| {
            std::fs::remove_file(pidfile).ok();
        },
        &|pid| {
            #[cfg(unix)]
            unsafe {
                libc::kill(pid as i32, libc::SIGTERM);
            }
            #[cfg(not(unix))]
            let _ = pid;
        },
        &|pid| {
            // kill -0 to test if alive
            #[cfg(unix)]
            {
                let result = unsafe { libc::kill(pid as i32, 0) };
                result == 0
            }
            #[cfg(not(unix))]
            {
                let _ = pid;
                false
            }
        },
        &|pid| {
            #[cfg(unix)]
            unsafe {
                libc::kill(pid as i32, libc::SIGKILL);
            }
            #[cfg(not(unix))]
            let _ = pid;
        },
        &|ms| std::thread::sleep(std::time::Duration::from_millis(ms)),
    )
}

// ── tests ─────────────────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tempfile::TempDir;

    use super::*;

    fn make_root(dir: &TempDir) -> std::path::PathBuf {
        let root = dir.path().to_path_buf();
        std::fs::create_dir_all(root.join(".run")).unwrap();
        root
    }

    // ── graceful_stop ────────────────────────────────────────────────────────

    #[test]
    fn graceful_stop_succeeds() {
        let r = graceful_stop("/fake/caddy", &|_| Ok((true, String::new()))).unwrap();
        assert!(matches!(r, StopResult::Stopped));
    }

    #[test]
    fn graceful_stop_connection_refused_is_not_running() {
        let r = graceful_stop("/fake/caddy", &|_| {
            Ok((false, "dial tcp: connect: connection refused".into()))
        })
        .unwrap();
        assert!(matches!(r, StopResult::NotRunning));
    }

    #[test]
    fn graceful_stop_unexpected_error() {
        let r = graceful_stop("/fake/caddy", &|_| {
            Ok((false, "some unexpected failure".into()))
        })
        .unwrap();
        assert!(matches!(r, StopResult::Error(_)));
    }

    // ── pid_is_caddy ─────────────────────────────────────────────────────────

    #[test]
    fn pid_is_caddy_true_when_comm_matches() {
        assert!(pid_is_caddy(42, &|_| Some("caddy".into())));
    }

    #[test]
    fn pid_is_caddy_false_when_comm_differs() {
        assert!(!pid_is_caddy(42, &|_| Some("nginx".into())));
    }

    #[test]
    fn pid_is_caddy_false_when_comm_absent() {
        assert!(!pid_is_caddy(42, &|_| None));
    }

    // ── kill_with_fallback ───────────────────────────────────────────────────

    #[test]
    fn kill_with_fallback_sigterm_sufficient() {
        let sigterm_count = Arc::new(Mutex::new(0u32));
        let sigkill_count = Arc::new(Mutex::new(0u32));
        let alive_calls = Arc::new(Mutex::new(0u32));
        let sc = sigterm_count.clone();
        let skc = sigkill_count.clone();
        let ac = alive_calls.clone();

        kill_with_fallback(
            99,
            1000,
            &|_| {
                *sc.lock().unwrap() += 1;
            },
            &|_| {
                let mut c = ac.lock().unwrap();
                *c += 1;
                // Die after first poll
                *c > 1
            },
            &|_| {
                *skc.lock().unwrap() += 1;
            },
            &|_| {}, // no real sleep in test
        );

        assert_eq!(*sigterm_count.lock().unwrap(), 1, "SIGTERM sent once");
        assert_eq!(*sigkill_count.lock().unwrap(), 0, "SIGKILL not needed");
    }

    #[test]
    fn kill_with_fallback_escalates_to_sigkill_when_alive() {
        let sigkill_count = Arc::new(Mutex::new(0u32));
        let skc = sigkill_count.clone();

        kill_with_fallback(
            99,
            200, // 1 step of 200ms
            &|_| {},
            &|_| true, // always alive
            &|_| {
                *skc.lock().unwrap() += 1;
            },
            &|_| {},
        );

        assert_eq!(
            *sigkill_count.lock().unwrap(),
            1,
            "SIGKILL escalation fires"
        );
    }

    // ── run_down ─────────────────────────────────────────────────────────────

    #[test]
    fn down_graceful_stop_succeeds() {
        let dir = TempDir::new().unwrap();
        let root = make_root(&dir);
        let pidfile = root.join(".run").join("caddy.pid");
        std::fs::write(&pidfile, "1234").unwrap();

        let removed = Arc::new(Mutex::new(false));
        let r = removed.clone();

        let result = run_down(
            &root,
            &|_| Some("/fake/caddy".into()),
            &|_| Ok((true, String::new())),
            &|_| None,
            &|_| None,
            &|_| {
                *r.lock().unwrap() = true;
            },
            &|_| {},
            &|_| false,
            &|_| {},
            &|_| {},
        );

        assert!(result.is_ok());
        assert!(
            *removed.lock().unwrap(),
            "pidfile should be removed on success"
        );
    }

    #[test]
    fn down_falls_back_to_pidfile_when_connection_refused() {
        let dir = TempDir::new().unwrap();
        let root = make_root(&dir);

        let sigterm_sent = Arc::new(Mutex::new(false));
        let st = sigterm_sent.clone();

        let result = run_down(
            &root,
            &|_| Some("/fake/caddy".into()),
            &|_| Ok((false, "connection refused".into())),
            &|_| Some("caddy".into()), // pid IS caddy
            &|_| Some("5678".into()),  // pidfile contains pid 5678
            &|_| {},
            &|_| {
                *st.lock().unwrap() = true;
            },
            &|_| false, // already dead after sigterm
            &|_| {},
            &|_| {},
        );

        assert!(result.is_ok());
        assert!(
            *sigterm_sent.lock().unwrap(),
            "SIGTERM should be sent to pid from pidfile"
        );
    }

    #[test]
    fn down_not_running_when_pidfile_empty() {
        let dir = TempDir::new().unwrap();
        let root = make_root(&dir);

        let result = run_down(
            &root,
            &|_| Some("/fake/caddy".into()),
            &|_| Ok((false, "connection refused".into())),
            &|_| None,
            &|_| None, // no pidfile
            &|_| {},
            &|_| {},
            &|_| false,
            &|_| {},
            &|_| {},
        );

        assert!(result.is_ok());
    }

    #[test]
    fn down_not_running_when_pid_is_not_caddy() {
        let dir = TempDir::new().unwrap();
        let root = make_root(&dir);

        let sigterm_sent = Arc::new(Mutex::new(false));
        let st = sigterm_sent.clone();

        let result = run_down(
            &root,
            &|_| Some("/fake/caddy".into()),
            &|_| Ok((false, "connection refused".into())),
            &|_| Some("nginx".into()), // pid is nginx, not caddy
            &|_| Some("9999".into()),
            &|_| {},
            &|_| {
                *st.lock().unwrap() = true;
            },
            &|_| false,
            &|_| {},
            &|_| {},
        );

        assert!(result.is_ok());
        assert!(
            !*sigterm_sent.lock().unwrap(),
            "should not signal non-caddy pid"
        );
    }

    #[test]
    fn down_errors_when_caddy_not_found() {
        let dir = TempDir::new().unwrap();
        let root = make_root(&dir);

        let result = run_down(
            &root,
            &|_| None, // caddy not found
            &|_| Ok((true, String::new())),
            &|_| None,
            &|_| None,
            &|_| {},
            &|_| {},
            &|_| false,
            &|_| {},
            &|_| {},
        );

        assert!(result.is_err());
        let msg = result.unwrap_err().to_string();
        assert!(
            msg.contains("caddy not built"),
            "error should mention build step"
        );
    }
}
