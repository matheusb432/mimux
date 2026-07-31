//! Operational subcommands for starting, stopping, and inspecting the detached server.

use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream},
    os::unix::process::CommandExt,
    path::Path,
    time::{Duration, Instant},
};

use infra::multiplexer::Multiplexer;

use crate::{
    cli::{MultiplexerKind, UpArgs},
    is_loopback,
};

/// Starts `mimux-serve` on loopback, waits up to five seconds for its listener, and records its
/// PID. The fixed fallback session comes from `--attach` or `MIMUX_SESSION`.
///
/// # Errors
///
/// Returns an error when state files cannot be accessed, a live instance is already recorded, the
/// child cannot start, or the listener is unavailable after five seconds.
pub fn run_up(args: UpArgs, mux: Option<MultiplexerKind>) -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    let port = resolve_port(args.port, |k| std::env::var(k).ok());
    let attach = args
        .attach
        .or_else(|| std::env::var("MIMUX_SESSION").ok())
        .filter(|s| !s.is_empty());

    std::fs::create_dir_all(".run")?;
    let pidfile = Path::new(".run/serve.pid");
    if let Some(pid) = read_live_pid(pidfile) {
        anyhow::bail!("mimux-serve already running (pid {pid}) - run 'mimux-serve down' first");
    }

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let port_reservation = TcpListener::bind(addr)
        .map_err(|error| anyhow::anyhow!("mimux-serve cannot start on {addr}: {error}"))?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(".run/serve.log")?;
    let mut cmd = std::process::Command::new(std::env::current_exe()?);
    cmd.args(detached_server_args(port, attach.as_deref(), mux));
    cmd.stdin(std::process::Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .process_group(0); // Keeps the server alive after the caller exits.
    drop(port_reservation);
    let mut child = cmd.spawn()?;

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = child.try_wait()? {
            anyhow::bail!(
                "mimux-serve exited at startup ({status}) - port {port} in use? See .run/serve.log"
            );
        }
        if TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok() {
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            anyhow::bail!("mimux-serve failed to listen on 127.0.0.1:{port} within 5s");
        }
        std::thread::sleep(Duration::from_millis(150));
    }

    std::fs::write(pidfile, child.id().to_string())?;
    println!(
        "mimux-serve up: http://127.0.0.1:{port}  ({}, pid {})",
        crate::mode_label(attach.as_deref()),
        child.id()
    );
    Ok(())
}

fn detached_server_args(
    port: u16,
    attach: Option<&str>,
    mux: Option<MultiplexerKind>,
) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(mux) = mux {
        args.extend(["--mux".to_owned(), mux.as_str().to_owned()]);
    }
    args.extend([
        "--interface".to_owned(),
        "127.0.0.1".to_owned(),
        "--port".to_owned(),
        port.to_string(),
    ]);
    if let Some(session) = attach {
        args.extend(["--attach".to_owned(), session.to_owned()]);
    }
    args
}

/// Stops the recorded mimux-serve: SIGTERM, short grace, SIGKILL fallback.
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
            println!("mimux-serve stopped (pid {pid}).");
        }
        None => println!("serve.pid is stale (no live mimux-serve) - removed."),
    }
    std::fs::remove_file(pidfile)?;
    Ok(())
}

/// Contains local listener, PID, and multiplexer status for `status --json`.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusReport {
    pub port: u16,
    pub listeners: Vec<String>,
    pub loopback_only: bool,
    pub pid: Option<i32>,
    pub mux_on_path: bool,
    pub sessions: Vec<String>,
}

/// Returns the recorded pid, but only while it is a live mimux-serve process.
pub fn read_live_pid(pidfile: &Path) -> Option<i32> {
    let pid: i32 = std::fs::read_to_string(pidfile).ok()?.trim().parse().ok()?;
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok();
    is_mimux_serve(comm.as_deref()).then_some(pid)
}

/// Prints the op status: loopback assertion on the resolved port, recorded
/// pid liveness, and the selected multiplexer session list.
///
/// # Errors
///
/// Returns an error when the JSON payload cannot be serialized.
pub fn run_status(multiplexer: &dyn Multiplexer, json: bool) -> anyhow::Result<()> {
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
        mux_on_path: multiplexer.executable_on_path(),
        sessions: multiplexer
            .live_sessions()
            .into_iter()
            .map(|name| name.as_ref().to_owned())
            .collect(),
    };

    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    println!(
        "mimux-serve port {} listeners: {}",
        report.port,
        report.listeners.join(", ")
    );
    if report.loopback_only {
        println!("OK: mimux-serve is loopback-only.");
    } else if report.listeners.is_empty() {
        println!("(not running — no listener on port {})", report.port);
    } else {
        eprintln!(
            "WARNING: mimux-serve is NOT loopback-only - refuse to expose. Run 'mimux-serve down'."
        );
    }
    match report.pid {
        Some(pid) => println!("pid: {pid} (.run/serve.pid)"),
        None => println!("pid: none (no live .run/serve.pid)"),
    }
    println!("\n{} sessions:", multiplexer.label());
    if !report.mux_on_path {
        eprintln!("WARNING: {} not on PATH", multiplexer.label());
    } else if report.sessions.is_empty() {
        println!("  (none running)");
    } else {
        for s in &report.sessions {
            println!("  {s}");
        }
    }
    Ok(())
}

/// Resolves the port in precedence order: explicit flag, `MIMUX_PORT`, then 7681.
/// Callers load `.env` with dotenvy, which preserves existing process variables.
pub fn resolve_port(flag: Option<u16>, env: impl Fn(&str) -> Option<String>) -> u16 {
    flag.or_else(|| env("MIMUX_PORT").and_then(|s| s.trim().parse().ok()))
        .unwrap_or(7681)
}

/// Returns LISTEN-state local addresses on `port` from `/proc/net/tcp` text.
pub fn listeners_on_port(proc_tcp: &str, port: u16) -> Vec<IpAddr> {
    proc_tcp
        .lines()
        .skip(1)
        .filter_map(parse_listen_line)
        .filter(|(p, _)| *p == port)
        .map(|(_, a)| a)
        .collect()
}

/// Parses a LISTEN row from `/proc/net/tcp` or `/proc/net/tcp6`.
/// Addresses use little-endian 32-bit groups, ports use big-endian hexadecimal, and state `0A`
/// means `TCP_LISTEN`.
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

/// Returns true only for a non-empty set of loopback listeners.
pub fn loopback_only(addrs: &[IpAddr]) -> bool {
    !addrs.is_empty() && addrs.iter().all(|a| is_loopback(*a))
}

/// Returns whether `/proc/<pid>/comm` identifies `mimux-serve`.
/// This guard prevents `down` from killing a process that reused a stale PID.
pub fn is_mimux_serve(comm: Option<&str>) -> bool {
    matches!(comm, Some(c) if c.trim() == "mimux-serve")
}

#[cfg(test)]
mod tests {
    use std::net::IpAddr;

    use super::*;

    // IPv4 addresses are one little-endian 32-bit group; state 0A is LISTEN.
    const TCP4: &str = "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:1E61 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 12345 1 0000000000000000 100 0 0 10 0
   1: 0100007F:0050 00000000:0000 01 00000000:00000000 00:00000000 00000000  1000        0 12346 1 0000000000000000 100 0 0 10 0";

    // IPv6 addresses are four little-endian 32-bit groups.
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
            resolve_port(None, |key| (key == "MIMUX_PORT").then(|| "8000".into())),
            8000
        );
        assert_eq!(resolve_port(None, |_| None), 7681);
    }

    #[test]
    fn detached_server_args_forward_mux_and_fixed_session() {
        assert_eq!(
            detached_server_args(
                7681,
                Some("self"),
                Some(crate::cli::MultiplexerKind::Zellij)
            ),
            [
                "--mux",
                "zellij",
                "--interface",
                "127.0.0.1",
                "--port",
                "7681",
                "--attach",
                "self"
            ]
        );
    }

    #[test]
    fn pid_is_live_mimux_serve_requires_comm_match() {
        assert!(is_mimux_serve(Some("mimux-serve\n")));
        assert!(!is_mimux_serve(Some("nginx\n")));
        assert!(!is_mimux_serve(None));
    }
}
