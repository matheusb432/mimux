use std::{
    io::{self, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream},
    os::unix::process::CommandExt,
    path::Path,
    time::{Duration, Instant},
};

use mimux_infra::multiplexer::Multiplexer;

use crate::{
    cli::{MultiplexerKind, UpArgs},
    is_loopback,
};

/// Starts `mimux-server` on loopback and records its PID after the listener accepts connections.
///
/// # Errors
///
/// Returns an error when state files cannot be accessed, a live instance is already recorded, the
/// child cannot start, or the listener remains unavailable for five seconds.
pub fn run_up(args: &UpArgs, mux: Option<MultiplexerKind>) -> anyhow::Result<()> {
    let port = resolve_port(args.port, |k| std::env::var(k).ok());

    std::fs::create_dir_all(".run")?;
    let pidfile = Path::new(".run/serve.pid");
    if let Some(pid) = read_live_pid(pidfile) {
        anyhow::bail!("mimux-server already running (pid {pid}) - run 'mimux-server down' first");
    }

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let port_reservation = TcpListener::bind(addr)
        .map_err(|error| anyhow::anyhow!("mimux-server cannot start on {addr}: {error}"))?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(".run/serve.log")?;
    let mut cmd = std::process::Command::new(std::env::current_exe()?);
    cmd.args(detached_server_args(port, mux));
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
                "mimux-server exited at startup ({status}) - port {port} in use? See .run/serve.log"
            );
        }
        if TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok() {
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            anyhow::bail!("mimux-server failed to listen on 127.0.0.1:{port} within 5s");
        }
        std::thread::sleep(Duration::from_millis(150));
    }

    std::fs::write(pidfile, child.id().to_string())?;
    println!(
        "mimux-server up: http://127.0.0.1:{port} (session picker, pid {})",
        child.id()
    );
    Ok(())
}

fn detached_server_args(port: u16, mux: Option<MultiplexerKind>) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(mux) = mux {
        args.extend([
            "--mux".to_owned(),
            mimux_models::TerminalMultiplexer::from(mux)
                .as_str()
                .to_owned(),
        ]);
    }
    args.extend([
        "--interface".to_owned(),
        "127.0.0.1".to_owned(),
        "--port".to_owned(),
        port.to_string(),
    ]);
    args
}

/// Stops the recorded server, escalating from SIGTERM to SIGKILL after two seconds.
/// Removes a stale or foreign PID file without signaling the process.
///
/// # Errors
///
/// Returns an error when SIGTERM cannot be sent or the PID file cannot be removed.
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
            println!("mimux-server stopped (pid {pid}).");
        }
        None => println!("serve.pid is stale (no live mimux-server) - removed."),
    }
    std::fs::remove_file(pidfile)?;
    Ok(())
}

#[derive(serde::Serialize)]
pub struct StatusReport {
    pub port: u16,
    pub listeners: Vec<String>,
    pub loopback_only: bool,
    pub pid: Option<i32>,
    pub mux_on_path: bool,
    pub sessions: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ListenerState<'addresses> {
    Absent,
    LoopbackOnly(&'addresses [IpAddr]),
    NonLoopback(&'addresses [IpAddr]),
}

impl<'addresses> ListenerState<'addresses> {
    fn from_addresses(addresses: &'addresses [IpAddr]) -> Self {
        if addresses.is_empty() {
            Self::Absent
        } else if addresses.iter().all(|address| is_loopback(*address)) {
            Self::LoopbackOnly(addresses)
        } else {
            Self::NonLoopback(addresses)
        }
    }
}

/// Returns the recorded PID only while `/proc` identifies a live `mimux-server` process.
#[must_use]
pub fn read_live_pid(pidfile: &Path) -> Option<i32> {
    let pid: i32 = std::fs::read_to_string(pidfile).ok()?.trim().parse().ok()?;
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok();
    is_mimux_server(comm.as_deref()).then_some(pid)
}

/// Writes server and multiplexer status as JSON or operator-facing text.
///
/// # Errors
///
/// Returns an error when the JSON payload cannot be serialized or output cannot be written.
pub fn run_status(multiplexer: &dyn Multiplexer, json: bool) -> anyhow::Result<()> {
    let port = resolve_port(None, |k| std::env::var(k).ok());

    let mut listeners: Vec<IpAddr> = Vec::new();
    for f in ["/proc/net/tcp", "/proc/net/tcp6"] {
        if let Ok(s) = std::fs::read_to_string(f) {
            listeners.extend(listeners_on_port(&s, port));
        }
    }
    let listener_state = ListenerState::from_addresses(&listeners);
    let report = StatusReport {
        port,
        listeners: listeners.iter().map(ToString::to_string).collect(),
        loopback_only: matches!(listener_state, ListenerState::LoopbackOnly(_)),
        pid: read_live_pid(Path::new(".run/serve.pid")),
        mux_on_path: multiplexer.executable_on_path(),
        sessions: multiplexer
            .session_names()?
            .into_iter()
            .map(|name| name.as_ref().to_owned())
            .collect(),
    };

    if json {
        let stdout = io::stdout();
        writeln!(stdout.lock(), "{}", serde_json::to_string_pretty(&report)?)?;
        return Ok(());
    }

    let stdout = io::stdout();
    let stderr = io::stderr();
    write_human_status(
        &report,
        listener_state,
        multiplexer.label(),
        stdout.lock(),
        stderr.lock(),
    )?;
    Ok(())
}

fn write_human_status(
    report: &StatusReport,
    listener_state: ListenerState<'_>,
    multiplexer_label: &str,
    mut stdout: impl Write,
    mut stderr: impl Write,
) -> io::Result<()> {
    match listener_state {
        ListenerState::Absent => writeln!(stdout, "listener: none on port {}", report.port)?,
        ListenerState::LoopbackOnly(listeners) => writeln!(
            stdout,
            "listener: local-only at {}",
            format_socket_addresses(listeners.iter().copied(), report.port)
        )?,
        ListenerState::NonLoopback(listeners) => writeln!(
            stderr,
            "warning: non-loopback listener at {}",
            format_socket_addresses(
                listeners
                    .iter()
                    .copied()
                    .filter(|address| !is_loopback(*address)),
                report.port,
            )
        )?,
    }

    match report.pid {
        Some(pid) => writeln!(stdout, "process: running (pid {pid})")?,
        None => writeln!(stdout, "process: not running")?,
    }
    writeln!(stdout, "\n{multiplexer_label} sessions:")?;
    if !report.mux_on_path {
        writeln!(stderr, "WARNING: {multiplexer_label} not on PATH")?;
    } else if report.sessions.is_empty() {
        writeln!(stdout, "  (none running)")?;
    } else {
        for session in &report.sessions {
            writeln!(stdout, "  {session}")?;
        }
    }
    Ok(())
}

fn format_socket_addresses(addresses: impl Iterator<Item = IpAddr>, port: u16) -> String {
    addresses
        .map(|address| SocketAddr::new(address, port).to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Resolves the port from the explicit flag, `MIMUX_PORT`, or 7681, in that order.
pub fn resolve_port(flag: Option<u16>, env: impl Fn(&str) -> Option<String>) -> u16 {
    flag.or_else(|| env("MIMUX_PORT").and_then(|s| s.trim().parse().ok()))
        .unwrap_or(7681)
}

/// Extracts matching LISTEN addresses from `/proc/net/tcp` or `/proc/net/tcp6` content.
pub fn listeners_on_port(proc_tcp: &str, port: u16) -> Vec<IpAddr> {
    proc_tcp
        .lines()
        .skip(1)
        .filter_map(parse_listen_line)
        .filter(|(p, _)| *p == port)
        .map(|(_, a)| a)
        .collect()
}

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
            for (i, chunk) in octets.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let g = u32::from_str_radix(&addr_hex[i * 8..(i + 1) * 8], 16).ok()?;
                chunk.copy_from_slice(&g.to_le_bytes());
            }
            IpAddr::V6(Ipv6Addr::from(octets))
        }
        _ => return None,
    };
    Some((port, addr))
}

/// Matches the Linux process name used to guard against stale PID reuse.
#[must_use]
pub fn is_mimux_server(comm: Option<&str>) -> bool {
    matches!(comm, Some(c) if matches!(c.trim(), "mimux-server" | "mimux-dev"))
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
        assert_eq!(listeners_on_port(TCP4, 80), Vec::<std::net::IpAddr>::new());
        assert_eq!(
            listeners_on_port(TCP4, 9999),
            Vec::<std::net::IpAddr>::new()
        );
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
    fn listener_state_distinguishes_absent_loopback_and_non_loopback() {
        assert_eq!(ListenerState::from_addresses(&[]), ListenerState::Absent);
        let loopback_addresses = ["127.0.0.1".parse().unwrap(), "::1".parse().unwrap()];
        assert_eq!(
            ListenerState::from_addresses(&loopback_addresses),
            ListenerState::LoopbackOnly(&loopback_addresses)
        );
        let mixed_addresses = [
            "127.0.0.1".parse().unwrap(),
            "192.168.1.10".parse().unwrap(),
        ];
        assert_eq!(
            ListenerState::from_addresses(&mixed_addresses),
            ListenerState::NonLoopback(&mixed_addresses)
        );
        let unspecified_address = ["::".parse().unwrap()];
        assert_eq!(
            ListenerState::from_addresses(&unspecified_address),
            ListenerState::NonLoopback(&unspecified_address)
        );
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
    fn detached_server_args_forward_mux_and_port() {
        assert_eq!(
            detached_server_args(7681, Some(crate::cli::MultiplexerKind::Tmux)),
            [
                "--mux",
                "tmux",
                "--interface",
                "127.0.0.1",
                "--port",
                "7681"
            ]
        );
    }

    #[test]
    fn pid_is_live_mimux_server_requires_comm_match() {
        assert!(is_mimux_server(Some("mimux-server\n")));
        assert!(is_mimux_server(Some("mimux-dev\n")));
        assert!(!is_mimux_server(Some("mimux-dev-other\n")));
        assert!(!is_mimux_server(Some("nginx\n")));
        assert!(!is_mimux_server(None));
    }
}
