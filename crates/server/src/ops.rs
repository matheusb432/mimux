//! Op-layer logic for `sapp-serve up/down/status` — the Rust port of the
//! retired scripts/up.ps1|down.ps1|status.ps1 (ADR-0004/0005). Pure decision
//! logic here is unit-tested; process/file side effects live in the run_* fns.

use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream},
    os::unix::process::CommandExt,
    path::Path,
    time::{Duration, Instant},
};

use infra::{agents_file, zellij};

use crate::{cli::UpArgs, is_loopback};

/// Starts a detached `sapp-serve` (serve mode) on loopback, verifies it
/// actually listens before claiming success (the old "dead port printed
/// success" bug), then records the pid. Mirror mode comes from `--attach`
/// or `$SAPP_SESSION`.
///
/// # Errors
///
/// Returns an error when a live instance is already recorded, the spawn
/// fails, or the child never starts listening (early exit or 5s timeout).
pub fn run_up(args: UpArgs) -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    let port = resolve_port(args.port, |k| std::env::var(k).ok());
    let attach = args
        .attach
        .or_else(|| std::env::var("SAPP_SESSION").ok())
        .filter(|s| !s.is_empty());

    std::fs::create_dir_all(".run")?;
    if let Some(state_path) = agents_file::default_state_path() {
        let _ = agents_file::ensure_debug_symlink(Path::new(".run"), &state_path);
    }
    let pidfile = Path::new(".run/serve.pid");
    if let Some(pid) = read_live_pid(pidfile) {
        anyhow::bail!("sapp-serve already running (pid {pid}) — run 'sapp-serve down' first");
    }

    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(".run/serve.log")?;
    let mut cmd = std::process::Command::new(std::env::current_exe()?);
    cmd.args(["--interface", "127.0.0.1", "--port", &port.to_string()]);
    if let Some(s) = &attach {
        cmd.args(["--attach", s]);
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .process_group(0); // survive the parent's terminal/session
    let mut child = cmd.spawn()?;

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = child.try_wait()? {
            anyhow::bail!(
                "sapp-serve exited at startup ({status}) — port {port} in use? See .run/serve.log"
            );
        }
        if TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok() {
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            anyhow::bail!("sapp-serve failed to listen on 127.0.0.1:{port} within 5s");
        }
        std::thread::sleep(Duration::from_millis(150));
    }

    std::fs::write(pidfile, child.id().to_string())?;
    println!(
        "sapp-serve up: http://127.0.0.1:{port}  ({}, pid {})",
        crate::mode_label(attach.as_deref()),
        child.id()
    );
    Ok(())
}

/// Stops the recorded sapp-serve: SIGTERM, short grace, SIGKILL fallback.
/// A stale or foreign pid (comm mismatch) is cleaned up, never killed.
///
/// # Errors
///
/// Returns an error when the signal cannot be sent or the pidfile cannot
/// be removed.
pub fn run_down() -> anyhow::Result<()> {
    let pidfile = Path::new(".run/serve.pid");
    if !pidfile.exists() {
        println!("No serve.pid - nothing to stop.");
        return Ok(());
    }
    match read_live_pid(pidfile) {
        Some(pid) => {
            use nix::sys::signal::{Signal, kill};
            let target = nix::unistd::Pid::from_raw(pid);
            kill(target, Signal::SIGTERM)?;
            let deadline = Instant::now() + Duration::from_secs(2);
            while Path::new(&format!("/proc/{pid}")).exists() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(100));
            }
            if Path::new(&format!("/proc/{pid}")).exists() {
                let _ = kill(target, Signal::SIGKILL);
            }
            println!("sapp-serve stopped (pid {pid}).");
        }
        None => println!("serve.pid is stale (no live sapp-serve) - removed."),
    }
    std::fs::remove_file(pidfile)?;
    Ok(())
}

/// Machine-readable `status --json` payload for the local sapp-serve/zellij layer.
/// TLS/Caddy checks live in the shell-tested `tls` recipe domain.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusReport {
    pub port: u16,
    pub listeners: Vec<String>,
    pub loopback_only: bool,
    pub pid: Option<i32>,
    pub zellij_on_path: bool,
    pub sessions: Vec<String>,
}

/// Returns the recorded pid, but only while it is a live sapp-serve process.
pub fn read_live_pid(pidfile: &Path) -> Option<i32> {
    let pid: i32 = std::fs::read_to_string(pidfile).ok()?.trim().parse().ok()?;
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok();
    is_sapp_serve(comm.as_deref()).then_some(pid)
}

/// Prints the op status: loopback assertion on the resolved port, recorded
/// pid liveness, and the zellij session list. `json` selects the machine form.
///
/// # Errors
///
/// Returns an error when the JSON payload cannot be serialized.
pub fn run_status(zellij: &str, json: bool) -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    let port = resolve_port(None, |k| std::env::var(k).ok());

    let mut listeners: Vec<IpAddr> = Vec::new();
    for f in ["/proc/net/tcp", "/proc/net/tcp6"] {
        if let Ok(s) = std::fs::read_to_string(f) {
            listeners.extend(listeners_on_port(&s, port));
        }
    }
    let report = StatusReport {
        port,
        listeners: listeners.iter().map(ToString::to_string).collect(),
        loopback_only: loopback_only(&listeners),
        pid: read_live_pid(Path::new(".run/serve.pid")),
        zellij_on_path: std::process::Command::new(zellij)
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success()),
        sessions: zellij::list_sessions(zellij),
    };

    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    println!(
        "sapp-serve port {} listeners: {}",
        report.port,
        report.listeners.join(", ")
    );
    if report.loopback_only {
        println!("OK: sapp-serve is loopback-only.");
    } else if report.listeners.is_empty() {
        println!("(not running — no listener on port {})", report.port);
    } else {
        eprintln!(
            "WARNING: sapp-serve is NOT loopback-only — refuse to expose. Run 'sapp-serve down'."
        );
    }
    match report.pid {
        Some(pid) => println!("pid: {pid} (.run/serve.pid)"),
        None => println!("pid: none (no live .run/serve.pid)"),
    }
    println!("\nzellij sessions:");
    if !report.zellij_on_path {
        eprintln!("WARNING: zellij not on PATH");
    } else if report.sessions.is_empty() {
        println!("  (none running)");
    } else {
        for s in &report.sessions {
            println!("  {s}");
        }
    }
    Ok(())
}

/// Resolves the port: explicit flag → `$SAPP_PORT` → 7681. (.env is loaded
/// into the process env by the callers via dotenvy, which never overrides
/// real environment variables.)
pub fn resolve_port(flag: Option<u16>, env: impl Fn(&str) -> Option<String>) -> u16 {
    flag.or_else(|| env("SAPP_PORT").and_then(|s| s.trim().parse().ok()))
        .unwrap_or(7681)
}

/// Returns the LISTEN-state local addresses on `port`, parsed from
/// /proc/net/tcp{,6} text.
pub fn listeners_on_port(proc_tcp: &str, port: u16) -> Vec<IpAddr> {
    proc_tcp
        .lines()
        .skip(1)
        .filter_map(parse_listen_line)
        .filter(|(p, _)| *p == port)
        .map(|(_, a)| a)
        .collect()
}

/// One /proc/net/tcp{,6} row → (port, addr) if it is a LISTEN socket.
/// Addresses are hex in kernel (little-endian u32 group) order; ports are
/// plain big-endian hex. State 0A = `TCP_LISTEN`.
fn parse_listen_line(line: &str) -> Option<(u16, IpAddr)> {
    let cols: Vec<&str> = line.split_whitespace().collect();
    if cols.len() < 4 || cols[3] != "0A" {
        return None;
    }
    let (addr_hex, port_hex) = cols[1].split_once(':')?;
    let port = u16::from_str_radix(port_hex, 16).ok()?;
    let addr = match addr_hex.len() {
        8 => IpAddr::V4(Ipv4Addr::from(
            u32::from_str_radix(addr_hex, 16).ok()?.swap_bytes(),
        )),
        32 => {
            let mut octets = [0u8; 16];
            for (i, chunk) in octets.chunks_exact_mut(4).enumerate() {
                let g = u32::from_str_radix(&addr_hex[i * 8..(i + 1) * 8], 16).ok()?;
                chunk.copy_from_slice(&g.to_le_bytes());
            }
            IpAddr::V6(Ipv6Addr::from(octets))
        }
        _ => return None,
    };
    Some((port, addr))
}

/// Positive assertion: at least one listener and every one is loopback.
/// Rejects 0.0.0.0, :: and explicit LAN IPs.
pub fn loopback_only(addrs: &[IpAddr]) -> bool {
    !addrs.is_empty() && addrs.iter().all(|a| is_loopback(*a))
}

/// Guard for `down`/pid-liveness: only treat the recorded pid as ours when
/// /proc/<pid>/comm says sapp-serve — a recycled pid must never be killed.
pub fn is_sapp_serve(comm: Option<&str>) -> bool {
    matches!(comm, Some(c) if c.trim() == "sapp-serve")
}

#[cfg(test)]
mod tests {
    use std::net::IpAddr;

    use super::*;

    // 0100007F:1E61 = 127.0.0.1:7777 (v4 addr is one little-endian u32), state 0A = LISTEN.
    const TCP4: &str = "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:1E61 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 12345 1 0000000000000000 100 0 0 10 0
   1: 0100007F:0050 00000000:0000 01 00000000:00000000 00:00000000 00000000  1000        0 12346 1 0000000000000000 100 0 0 10 0";

    // ::1:7777 LISTEN and [::]:7777 LISTEN (v6 addr is four little-endian u32 groups).
    const TCP6: &str = "\
  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 00000000000000000000000001000000:1E61 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 22345 1 0000000000000000 100 0 0 10 0
   1: 00000000000000000000000000000000:1E61 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 22346 1 0000000000000000 100 0 0 10 0";

    #[test]
    fn finds_v4_listener_on_port() {
        let l = listeners_on_port(TCP4, 7777);
        assert_eq!(l, vec!["127.0.0.1".parse::<IpAddr>().unwrap()]);
    }

    #[test]
    fn ignores_non_listen_states_and_other_ports() {
        // the port-80 row is state 01 (ESTABLISHED), not LISTEN
        assert!(listeners_on_port(TCP4, 80).is_empty());
        assert!(listeners_on_port(TCP4, 9999).is_empty());
    }

    #[test]
    fn finds_v6_listeners_on_port() {
        let l = listeners_on_port(TCP6, 7777);
        assert_eq!(
            l,
            vec![
                "::1".parse::<IpAddr>().unwrap(),
                "::".parse::<IpAddr>().unwrap()
            ]
        );
    }

    // Regression coverage for the retired PowerShell loopback assertion.
    #[test]
    fn loopback_only_rejects_empty_and_any_nonloopback() {
        assert!(!loopback_only(&[]));
        assert!(loopback_only(&["127.0.0.1".parse().unwrap()]));
        assert!(loopback_only(&[
            "127.0.0.1".parse().unwrap(),
            "::1".parse().unwrap()
        ]));
        assert!(!loopback_only(&["0.0.0.0".parse().unwrap()]));
        assert!(!loopback_only(&[
            "127.0.0.1".parse().unwrap(),
            "192.168.1.10".parse().unwrap()
        ]));
        assert!(!loopback_only(&["::".parse().unwrap()]));
    }

    #[test]
    fn resolve_port_precedence_flag_env_default() {
        assert_eq!(resolve_port(Some(9000), |_| Some("8000".into())), 9000);
        assert_eq!(
            resolve_port(None, |k| (k == "SAPP_PORT").then(|| "8000".into())),
            8000
        );
        assert_eq!(resolve_port(None, |_| None), 7681);
    }

    #[test]
    fn pid_is_live_sapp_serve_requires_comm_match() {
        assert!(is_sapp_serve(Some("sapp-serve\n")));
        assert!(!is_sapp_serve(Some("nginx\n")));
        assert!(!is_sapp_serve(None));
    }
}
