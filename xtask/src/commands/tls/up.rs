// migrates scripts/caddy-up.sh
// caddy-up.sh was [unix]-only; setsid/ss checks inside the verb catch non-Linux
// at runtime — no [unix] recipe attribute needed (consistent with Task 3: status/down).
use std::path::Path;

use anyhow::{Result, bail};

use crate::{caddy, env};

/// Pure `tls up` logic — all I/O injected for unit-test isolation.
///
/// Seam summary (each is a distinct I/O boundary):
/// - `resolve_caddy`: locate the Caddy binary.
/// - `ip_output_fn`: feed `ip -4 -o addr show scope global` text for LAN-IP assertion.
/// - `read_template`: read the Caddyfile template from the given path.
/// - `write_file`: write rendered text to a path (may create parent dirs).
/// - `sapp_check`: `(sapp_port) → bool` — `true` if sapp-serve is listening (warn if false).
/// - `run_validate`: `(exe, cfg) → Result<()>` — runs `caddy validate`.
/// - `run_reload`: `(exe, cfg) → bool` — tries `caddy reload`; `true` = reload OK.
/// - `setsid_available`, `ss_available`: binary-presence gates.
/// - `spawn_caddy`: `(exe, cfg, log_path) → Result<u32>` — forks Caddy with setsid.
/// - `write_pidfile`: `(pidfile, pid) → Result<()>`.
/// - `pid_alive`: `(pid) → bool`.
/// - `listener_bound`: `(lan_ip, port) → bool`.
/// - `sleep_ms`: inject sleep for polling.
/// - `read_log`: `(log_path) → String` — diagnostic tail on failure.
// Many seams are necessary: each is a distinct I/O boundary required for unit-test isolation.
#[allow(clippy::too_many_arguments)]
pub fn run_up(
    root: &Path,
    resolve_caddy: &dyn Fn(&Path) -> Option<String>,
    ip_output_fn: &dyn Fn() -> Option<String>,
    read_template: &dyn Fn(&Path) -> Result<String>,
    write_file: &dyn Fn(&Path, &str) -> Result<()>,
    sapp_check: &dyn Fn(&str) -> bool,
    run_validate: &dyn Fn(&str, &str) -> Result<()>,
    run_reload: &dyn Fn(&str, &str) -> bool,
    setsid_available: &dyn Fn() -> bool,
    ss_available: &dyn Fn() -> bool,
    spawn_caddy: &dyn Fn(&str, &str, &Path) -> Result<u32>,
    write_pidfile: &dyn Fn(&Path, u32) -> Result<()>,
    pid_alive: &dyn Fn(u32) -> bool,
    listener_bound: &dyn Fn(&str, &str) -> bool,
    sleep_ms: &dyn Fn(u64),
    read_log: &dyn Fn(&Path) -> String,
) -> Result<()> {
    let exe = resolve_caddy(root)
        .ok_or_else(|| anyhow::anyhow!("caddy not built - run 'just build-caddy' first."))?;

    let env_file = root.join(".env");
    caddy::assert_lan_ip_assigned(&env_file, ip_output_fn)?;

    let state_dir = root.join(".run");
    let data_dir = root.join("secrets").join("caddy-data");
    let cfg_path = state_dir.join("Caddyfile");
    let log_path = state_dir.join("caddy.log");
    let pidfile = state_dir.join("caddy.pid");

    let tmpl_path = root.join("config").join("Caddyfile.tmpl");
    let template = read_template(&tmpl_path)?;
    let rendered = caddy::build_caddyfile(&caddy::CaddyfileCfg {
        template: &template,
        env_file: &env_file,
        data_dir: &data_dir.to_string_lossy(),
        prod: true, // tls up always serves production certs
    })?;
    write_file(&cfg_path, &rendered)?;

    let domain = env::dotenv_get(&env_file, "DDNS_DOMAIN")?.unwrap_or_default();
    let port = env::dotenv_get(&env_file, "CADDY_PORT")?.unwrap_or_default();
    let lan_ip = env::dotenv_get(&env_file, "CADDY_LAN_IP")?.unwrap_or_default();
    let sapp_port = env::dotenv_get(&env_file, "SAPP_PORT")?.unwrap_or_default();
    let url = format!("https://{domain}.ddns.example:{port}");

    if !sapp_check(&sapp_port) {
        eprintln!(
            "warning: sapp-serve is not listening on 127.0.0.1:{sapp_port}; run 'just up' first."
        );
    }

    println!("Validating Caddyfile ...");
    let cfg_str = cfg_path.to_string_lossy().into_owned();
    run_validate(&exe, &cfg_str)?;

    if run_reload(&exe, &cfg_str) {
        println!("Caddy reloaded: {url} ({lan_ip}:{port} -> 127.0.0.1:{sapp_port})");
        return Ok(());
    }

    if !setsid_available() {
        bail!("setsid not found; install util-linux.");
    }
    if !ss_available() {
        bail!("ss not found; install iproute2.");
    }

    let pid = spawn_caddy(&exe, &cfg_str, &log_path)?;
    write_pidfile(&pidfile, pid)?;

    // Poll up to 5 s (25 × 200 ms) for the listener to appear.
    const POLL_STEPS: u32 = 25;
    const POLL_MS: u64 = 200;

    for _ in 0..POLL_STEPS {
        if !pid_alive(pid) {
            eprintln!("Caddy exited during startup. Last log lines:");
            eprint!("{}", read_log(&log_path));
            std::fs::remove_file(&pidfile).ok();
            bail!("Caddy exited during startup");
        }
        if listener_bound(&lan_ip, &port) {
            println!("Caddy started: {url} ({lan_ip}:{port} -> 127.0.0.1:{sapp_port}, pid {pid})");
            return Ok(());
        }
        sleep_ms(POLL_MS);
    }

    eprint!(
        "Caddy did not listen on {lan_ip}:{port} within 5s. Last log lines:\n{}",
        read_log(&log_path)
    );
    bail!("Caddy did not listen on {lan_ip}:{port} within 5s");
}

/// Production entry point — wires real I/O into [`run_up`].
pub fn exec(root: &Path) -> Result<()> {
    use std::process::Stdio;

    // Mirror `mkdir -p "$state_dir" "$data_dir"` from caddy-up.sh.
    std::fs::create_dir_all(root.join(".run"))?;
    std::fs::create_dir_all(root.join("secrets").join("caddy-data"))?;

    run_up(
        root,
        &|r| {
            caddy::resolve_caddy_exe(r, &|t| {
                which::which(t)
                    .ok()
                    .map(|p| p.to_string_lossy().into_owned())
            })
        },
        &|| {
            std::process::Command::new("ip")
                .args(["-4", "-o", "addr", "show", "scope", "global"])
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        },
        &|p| Ok(std::fs::read_to_string(p)?),
        &|path, content| {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            Ok(std::fs::write(path, content)?)
        },
        &|sapp_port| {
            // Non-fatal probe: return true (= listening) when ss is unavailable.
            let target = format!("127.0.0.1:{sapp_port}");
            if which::which("ss").is_err() {
                return true;
            }
            std::process::Command::new("ss")
                .args(["-ltnH"])
                .output()
                .map(|o| {
                    String::from_utf8_lossy(&o.stdout)
                        .lines()
                        .any(|l| l.split_whitespace().nth(3).unwrap_or("") == target)
                })
                .unwrap_or(true)
        },
        &|exe, cfg| {
            let s = std::process::Command::new(exe)
                .args(["validate", "--config", cfg, "--adapter", "caddyfile"])
                .status()?;
            if !s.success() {
                bail!("caddy validate failed (exit {})", s.code().unwrap_or(-1));
            }
            Ok(())
        },
        &|exe, cfg| {
            std::process::Command::new(exe)
                .args(["reload", "--config", cfg, "--adapter", "caddyfile"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        },
        &|| which::which("setsid").is_ok(),
        &|| which::which("ss").is_ok(),
        &|exe, cfg, log| {
            use std::fs::OpenOptions;
            // Truncate log before starting (mirrors `: >"$log_path"` in caddy-up.sh).
            let f = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(log)?;
            let f2 = f.try_clone()?;
            let child = std::process::Command::new("setsid")
                .args([exe, "run", "--config", cfg, "--adapter", "caddyfile"])
                .stdout(Stdio::from(f))
                .stderr(Stdio::from(f2))
                .spawn()?;
            Ok(child.id())
        },
        &|pidfile, pid| Ok(std::fs::write(pidfile, format!("{pid}\n"))?),
        &|pid| {
            #[cfg(unix)]
            {
                unsafe { libc::kill(pid as i32, 0) == 0 }
            }
            #[cfg(not(unix))]
            {
                let _ = pid;
                false
            }
        },
        &|lan_ip, port| {
            let target = format!("{lan_ip}:{port}");
            std::process::Command::new("ss")
                .args(["-ltnH"])
                .output()
                .map(|o| {
                    String::from_utf8_lossy(&o.stdout)
                        .lines()
                        .any(|l| l.split_whitespace().nth(3).unwrap_or("") == target)
                })
                .unwrap_or(false)
        },
        &|ms| std::thread::sleep(std::time::Duration::from_millis(ms)),
        &|log| std::fs::read_to_string(log).unwrap_or_default(),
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
        std::fs::create_dir_all(root.join("secrets/caddy-data")).unwrap();
        std::fs::write(
            root.join(".env"),
            "DDNS_DOMAIN=test\n\
             CADDY_PORT=8443\n\
             CADDY_LAN_IP=192.168.1.5\n\
             SAPP_PORT=7681\n\
             DDNS_TOKEN=tok\n",
        )
        .unwrap();
        root
    }

    fn lan_ip_output() -> Option<String> {
        Some("2: eth0    inet 192.168.1.5/24 brd 192.168.1.255 scope global eth0\n".to_owned())
    }

    fn minimal_template(_: &Path) -> Result<String> {
        Ok("{\n\
            \tacme_ca ${ACME_CA}\n\
            \tstorage file_system { root ${CADDY_DATA_DIR} }\n\
            }\n\
            ${DDNS_DOMAIN}.ddns.example:${CADDY_PORT} {\n\
            \tbind ${CADDY_LAN_IP}\n\
            \ttls { dns ddns ${DDNS_TOKEN} }\n\
            \treverse_proxy 127.0.0.1:${SAPP_PORT}\n\
            }\n"
        .to_owned())
    }

    /// Helper: call `run_up` with sensible defaults for seams not under test.
    #[allow(clippy::too_many_arguments)]
    fn call_run_up_with<F, G>(
        root: &Path,
        resolve: F,
        run_reload: G,
        setsid_available: &dyn Fn() -> bool,
        ss_available: &dyn Fn() -> bool,
        spawn_caddy: &dyn Fn(&str, &str, &Path) -> Result<u32>,
        pid_alive: &dyn Fn(u32) -> bool,
        listener_bound: &dyn Fn(&str, &str) -> bool,
    ) -> Result<()>
    where
        F: Fn(&Path) -> Option<String>,
        G: Fn(&str, &str) -> bool,
    {
        run_up(
            root,
            &resolve,
            &lan_ip_output,
            &minimal_template,
            &|_, _| Ok(()),
            &|_| true,
            &|_, _| Ok(()),
            &run_reload,
            setsid_available,
            ss_available,
            spawn_caddy,
            &|_, _| Ok(()),
            pid_alive,
            listener_bound,
            &|_| {},
            &|_| String::new(),
        )
    }

    #[test]
    fn up_errors_when_caddy_not_found() {
        let dir = TempDir::new().unwrap();
        let root = make_root(&dir);
        let err = call_run_up_with(
            &root,
            |_| None, // caddy not found
            |_, _| false,
            &|| true,
            &|| true,
            &|_, _, _| Ok(42),
            &|_| true,
            &|_, _| false,
        )
        .unwrap_err();
        assert!(err.to_string().contains("caddy not built"), "got: {err}");
    }

    #[test]
    fn up_reload_path_succeeds() {
        let dir = TempDir::new().unwrap();
        let root = make_root(&dir);
        let result = call_run_up_with(
            &root,
            |_| Some("/fake/caddy".into()),
            |_, _| true, // reload succeeds → short-circuit, no fork
            &|| true,
            &|| true,
            &|_, _, _| Ok(42),
            &|_| true,
            &|_, _| false,
        );
        assert!(result.is_ok(), "expected ok: {:?}", result);
    }

    #[test]
    fn up_setsid_not_found_errors() {
        let dir = TempDir::new().unwrap();
        let root = make_root(&dir);
        let err = call_run_up_with(
            &root,
            |_| Some("/fake/caddy".into()),
            |_, _| false, // reload fails → fork path
            &|| false,    // setsid missing
            &|| true,
            &|_, _, _| Ok(42),
            &|_| true,
            &|_, _| false,
        )
        .unwrap_err();
        assert!(err.to_string().contains("setsid not found"), "got: {err}");
    }

    #[test]
    fn up_ss_not_found_errors() {
        let dir = TempDir::new().unwrap();
        let root = make_root(&dir);
        let err = call_run_up_with(
            &root,
            |_| Some("/fake/caddy".into()),
            |_, _| false,
            &|| true,
            &|| false, // ss missing
            &|_, _, _| Ok(42),
            &|_| true,
            &|_, _| false,
        )
        .unwrap_err();
        assert!(err.to_string().contains("ss not found"), "got: {err}");
    }

    #[test]
    fn up_fork_listener_binds_succeeds() {
        let dir = TempDir::new().unwrap();
        let root = make_root(&dir);
        let poll_count = Arc::new(Mutex::new(0u32));
        let pc = poll_count.clone();
        let result = call_run_up_with(
            &root,
            |_| Some("/fake/caddy".into()),
            |_, _| false, // fork path
            &|| true,
            &|| true,
            &|_, _, _| Ok(42),
            &|_| true, // always alive
            &move |_, _| {
                let mut c = pc.lock().unwrap();
                *c += 1;
                *c >= 2 // binds on second poll
            },
        );
        assert!(result.is_ok(), "expected ok: {:?}", result);
    }

    #[test]
    fn up_fork_pid_dies_errors() {
        let dir = TempDir::new().unwrap();
        let root = make_root(&dir);
        let err = call_run_up_with(
            &root,
            |_| Some("/fake/caddy".into()),
            |_, _| false,
            &|| true,
            &|| true,
            &|_, _, _| Ok(42),
            &|_| false, // pid dies on first check
            &|_, _| false,
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("exited during startup"),
            "got: {err}"
        );
    }

    #[test]
    fn up_fork_timeout_errors() {
        let dir = TempDir::new().unwrap();
        let root = make_root(&dir);
        let err = call_run_up_with(
            &root,
            |_| Some("/fake/caddy".into()),
            |_, _| false,
            &|| true,
            &|| true,
            &|_, _, _| Ok(42),
            &|_| true,     // always alive
            &|_, _| false, // never binds
        )
        .unwrap_err();
        assert!(err.to_string().contains("did not listen"), "got: {err}");
    }
}
