// migrates scripts/cert.sh, scripts/cert-unix.sh
// cert-unix.sh was `exec bash scripts/cert.sh "$@"` (the [unix] shim); cert.sh was the
// shared implementation (also the [windows] legacy path). Both scripts are consolidated
// here into one verb. Platform branch: Linux is the supported path; non-Linux stubs out
// with a clear compile-time message via cfg!(target_os) rather than silently dropping
// the behaviour (noted in commit and report).
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

use crate::{caddy, env};

/// Pure `tls cert` logic — all I/O injected for unit-test isolation.
///
/// Seam summary:
/// - `resolve_caddy`: locate the Caddy binary.
/// - `read_template`: read the Caddyfile template from the given path.
/// - `write_file`: write rendered text to a path.
/// - `run_validate`: `(exe, cfg) → Result<()>` — runs `caddy validate`.
/// - `spawn_caddy_bg`: `(exe, cfg) → Result<u32>` — spawns `caddy run` in background.
/// - `kill_pid`: `(pid)` — terminate the background Caddy (mirrors `trap cleanup EXIT`).
/// - `find_cert`: `(fqdn) → Option<PathBuf>` — look up the cert file under data_dir.
/// - `sleep_ms`: inject sleep for polling.
/// - `is_cert_valid`: `(cert_path) → Result<bool>` — `openssl x509 -checkend 0` seam.
/// - `read_cert_expiry`: `(cert_path) → Result<String>` — returns ISO date string.
// Many seams are necessary: each is a distinct I/O boundary required for unit-test isolation.
#[allow(clippy::too_many_arguments)]
pub fn run_cert(
    root: &Path,
    prod: bool,
    resolve_caddy: &dyn Fn(&Path) -> Option<String>,
    read_template: &dyn Fn(&Path) -> Result<String>,
    write_file: &dyn Fn(&Path, &str) -> Result<()>,
    run_validate: &dyn Fn(&str, &str) -> Result<()>,
    spawn_caddy_bg: &dyn Fn(&str, &str) -> Result<u32>,
    kill_pid: &dyn Fn(u32),
    find_cert: &dyn Fn(&str) -> Option<PathBuf>,
    sleep_ms: &dyn Fn(u64),
    is_cert_valid: &dyn Fn(&Path) -> Result<bool>,
    read_cert_expiry: &dyn Fn(&Path) -> Result<String>,
) -> Result<()> {
    let exe = resolve_caddy(root)
        .ok_or_else(|| anyhow::anyhow!("caddy not built - run 'just build-caddy' first."))?;

    let env_file = root.join(".env");
    let state_dir = root.join(".run");
    let data_dir = root.join("secrets").join("caddy-data");
    let cfg_path = state_dir.join("Caddyfile");

    let tmpl_path = root.join("config").join("Caddyfile.tmpl");
    let template = read_template(&tmpl_path)?;
    let rendered = caddy::build_caddyfile(&caddy::CaddyfileCfg {
        template: &template,
        env_file: &env_file,
        data_dir: &data_dir.to_string_lossy(),
        prod,
    })?;
    write_file(&cfg_path, &rendered)?;

    let domain = env::dotenv_get(&env_file, "DDNS_DOMAIN")?.unwrap_or_default();
    let fqdn = format!("{domain}.ddns.example");
    let ca_name = if prod { "production" } else { "STAGING" };

    println!("Validating Caddyfile ...");
    let cfg_str = cfg_path.to_string_lossy().into_owned();
    run_validate(&exe, &cfg_str)?;

    println!(
        "Obtaining cert for {fqdn} from Let's Encrypt {ca_name} (DNS-01 can take 30-120s) ..."
    );
    let pid = spawn_caddy_bg(&exe, &cfg_str)?;

    // Poll up to 120 s (60 × 2 s) for the cert to appear.
    const POLL_STEPS: u32 = 60;
    const POLL_MS: u64 = 2_000;

    let cert_opt = {
        let mut found = None;
        for _ in 0..POLL_STEPS {
            if let Some(c) = find_cert(&fqdn) {
                found = Some(c);
                break;
            }
            sleep_ms(POLL_MS);
        }
        found
    };

    // Always stop the background Caddy (mirrors `trap cleanup EXIT INT TERM`).
    kill_pid(pid);

    let cert_path = cert_opt.ok_or_else(|| {
        anyhow::anyhow!(
            "no cert under {} within 120s. Check DDNS_TOKEN, the desktop clock, and just status.",
            data_dir.display()
        )
    })?;

    if !is_cert_valid(&cert_path)? {
        bail!("cert present but expired: {}", cert_path.display());
    }

    let iso_date = read_cert_expiry(&cert_path)?;
    println!("Cert for {fqdn} is present and unexpired until {iso_date} ({ca_name}).");
    Ok(())
}

/// Production entry point — wires real I/O into [`run_cert`].
///
/// Non-Linux platforms: the original `cert-unix.sh` and `cert.sh` scripts have been
/// retired. Linux is the only supported path; non-Linux compiles but bails at runtime.
pub fn exec(root: &Path, prod: bool) -> Result<()> {
    if !cfg!(target_os = "linux") {
        bail!(
            "tls cert is only supported on Linux; \
             the non-Linux shell scripts (cert.sh/cert-unix.sh) have been retired."
        );
    }

    use std::{
        process::Stdio,
        sync::{
            Arc,
            atomic::{AtomicI32, Ordering},
        },
    };

    let state_dir = root.join(".run");
    let data_dir = root.join("secrets").join("caddy-data");
    let env_file = root.join(".env");

    // Fail-fast before spawning caddy: verify DDNS_DOMAIN is present in .env.
    let _ = env::dotenv_get(&env_file, "DDNS_DOMAIN")?
        .ok_or_else(|| anyhow::anyhow!("missing required .env value: DDNS_DOMAIN"))?;

    // Mirror `mkdir -p "$state_dir" "$data_dir"` from cert.sh.
    std::fs::create_dir_all(&state_dir)?;
    std::fs::create_dir_all(&data_dir)?;

    let data_dir_for_closure = data_dir.clone();

    // Track the spawned child PID for the signal handler. Starts at -1 (no child yet).
    let child_pid = Arc::new(AtomicI32::new(-1));

    // Install SIGINT / SIGTERM / SIGHUP handler (mirrors `trap cleanup EXIT INT TERM` in
    // cert.sh). Scoped to this verb: only installed when cert::exec() runs. The atomic
    // stays -1 until spawn_caddy_bg fires, so the handler is inert before then.
    {
        let pid_for_handler = child_pid.clone();
        ctrlc::set_handler(move || {
            // swap -1 in atomically so a concurrent kill_pid can't double-kill.
            let pid = pid_for_handler.swap(-1, Ordering::SeqCst);
            if pid > 0 {
                #[cfg(unix)]
                unsafe {
                    let _ = libc::kill(pid, libc::SIGTERM);
                    // Reap the child so it doesn't linger as a zombie.
                    let _ = libc::waitpid(pid, std::ptr::null_mut(), 0);
                }
            }
            std::process::exit(130);
        })?;
    }

    let pid_for_spawn = child_pid.clone();
    let pid_for_kill = child_pid.clone();

    run_cert(
        root,
        prod,
        &|r| {
            caddy::resolve_caddy_exe(r, &|t| {
                which::which(t)
                    .ok()
                    .map(|p| p.to_string_lossy().into_owned())
            })
        },
        &|p| Ok(std::fs::read_to_string(p)?),
        &|path, content| {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            Ok(std::fs::write(path, content)?)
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
        &move |exe, cfg| {
            let child = std::process::Command::new(exe)
                .args(["run", "--config", cfg, "--adapter", "caddyfile"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            let pid = child.id();
            // Arm the signal handler now that we have a real child to kill.
            pid_for_spawn.store(pid as i32, Ordering::SeqCst);
            Ok(pid)
        },
        &move |pid| {
            // Disarm the signal handler before killing so it can't double-kill a recycled PID.
            pid_for_kill.store(-1, Ordering::SeqCst);
            #[cfg(unix)]
            unsafe {
                let _ = libc::kill(pid as i32, libc::SIGTERM);
                // Reap the child (mirrors `wait "$caddy_pid"` in cert.sh) to avoid zombies.
                let _ = libc::waitpid(pid as i32, std::ptr::null_mut(), 0);
            }
            #[cfg(not(unix))]
            let _ = pid;
        },
        // Use the fqdn param passed by run_cert (computed from the same .env) rather than
        // capturing a separate fqdn_for_closure — they were always identical.
        &move |fqdn| caddy::find_caddy_cert(&data_dir_for_closure, fqdn, prod),
        &|ms| std::thread::sleep(std::time::Duration::from_millis(ms)),
        &|cert_path| {
            let out = std::process::Command::new("openssl")
                .args(["x509", "-checkend", "0", "-noout", "-in"])
                .arg(cert_path)
                .output()?;
            Ok(out.status.success())
        },
        &|cert_path| {
            let out = std::process::Command::new("openssl")
                .args(["x509", "-enddate", "-noout", "-in"])
                .arg(cert_path)
                .output()?;
            let stdout = String::from_utf8_lossy(&out.stdout);
            let not_after = stdout
                .lines()
                .find_map(|l| l.strip_prefix("notAfter="))
                .unwrap_or(stdout.trim())
                .to_owned();
            // Attempt ISO format via `date -u -d "<not_after>" +%Y-%m-%d` (GNU date).
            let iso = std::process::Command::new("date")
                .args(["-u", "-d", &not_after, "+%Y-%m-%d"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or(not_after);
            Ok(iso)
        },
    )
}

// ── tests ─────────────────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    };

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

    #[test]
    fn cert_errors_when_caddy_not_found() {
        let dir = TempDir::new().unwrap();
        let root = make_root(&dir);
        let err = run_cert(
            &root,
            false,
            &|_| None, // caddy not found
            &minimal_template,
            &|_, _| Ok(()),
            &|_, _| Ok(()),
            &|_, _| Ok(99),
            &|_| {},
            &|_| None,
            &|_| {},
            &|_| Ok(true),
            &|_| Ok("2099-01-01".into()),
        )
        .unwrap_err();
        assert!(err.to_string().contains("caddy not built"), "got: {err}");
    }

    #[test]
    fn cert_errors_when_no_cert_within_deadline() {
        let dir = TempDir::new().unwrap();
        let root = make_root(&dir);
        let err = run_cert(
            &root,
            false,
            &|_| Some("/fake/caddy".into()),
            &minimal_template,
            &|_, _| Ok(()),
            &|_, _| Ok(()),
            &|_, _| Ok(99),
            &|_| {},
            &|_| None, // never finds cert
            &|_| {},
            &|_| Ok(true),
            &|_| Ok("2099-01-01".into()),
        )
        .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("no cert"), "got: {msg}");
        assert!(msg.contains("120s"), "got: {msg}");
    }

    #[test]
    fn cert_errors_when_cert_expired() {
        let dir = TempDir::new().unwrap();
        let root = make_root(&dir);
        let cert_file = dir.path().join("fake.crt");
        std::fs::write(&cert_file, "fake-pem").unwrap();
        let cp = cert_file.clone();
        let err = run_cert(
            &root,
            false,
            &|_| Some("/fake/caddy".into()),
            &minimal_template,
            &|_, _| Ok(()),
            &|_, _| Ok(()),
            &|_, _| Ok(99),
            &|_| {},
            &move |_| Some(cp.clone()), // cert found immediately
            &|_| {},
            &|_| Ok(false), // expired
            &|_| Ok("2020-01-01".into()),
        )
        .unwrap_err();
        assert!(err.to_string().contains("expired"), "got: {err}");
    }

    #[test]
    fn cert_success_prints_expiry() {
        let dir = TempDir::new().unwrap();
        let root = make_root(&dir);
        let cert_file = dir.path().join("fake.crt");
        std::fs::write(&cert_file, "fake-pem").unwrap();
        let cp = cert_file.clone();
        let result = run_cert(
            &root,
            false,
            &|_| Some("/fake/caddy".into()),
            &minimal_template,
            &|_, _| Ok(()),
            &|_, _| Ok(()),
            &|_, _| Ok(99),
            &|_| {},
            &move |_| Some(cp.clone()),
            &|_| {},
            &|_| Ok(true), // valid
            &|_| Ok("2099-12-31".into()),
        );
        assert!(result.is_ok(), "expected ok: {:?}", result);
    }

    /// Verify that `prod = true` causes the rendered Caddyfile to contain the
    /// production ACME CA URL — the core correctness of the --prod flag.
    #[test]
    fn cert_prod_flag_renders_production_ca() {
        let dir = TempDir::new().unwrap();
        let root = make_root(&dir);
        let captured = Arc::new(Mutex::new(String::new()));
        let cap = captured.clone();
        let cert_file = dir.path().join("fake.crt");
        std::fs::write(&cert_file, "fake-pem").unwrap();
        let cp = cert_file.clone();

        run_cert(
            &root,
            true, // prod = true
            &|_| Some("/fake/caddy".into()),
            &minimal_template,
            &move |_, content| {
                *cap.lock().unwrap() = content.to_owned();
                Ok(())
            },
            &|_, _| Ok(()),
            &|_, _| Ok(99),
            &|_| {},
            &move |_| Some(cp.clone()),
            &|_| {},
            &|_| Ok(true),
            &|_| Ok("2099-12-31".into()),
        )
        .unwrap();

        let content = captured.lock().unwrap().clone();
        assert!(
            content.contains("acme-v02.api.letsencrypt.org"),
            "prod CA should be in rendered Caddyfile, got:\n{content}"
        );
        assert!(
            !content.contains("acme-staging"),
            "staging CA must NOT appear in prod render, got:\n{content}"
        );
    }

    /// `kill_pid` must be called on the timeout path so the background Caddy is not orphaned.
    #[test]
    fn cert_timeout_invokes_kill_pid() {
        let dir = TempDir::new().unwrap();
        let root = make_root(&dir);
        let killed = Arc::new(AtomicBool::new(false));
        let killed_c = killed.clone();
        let _ = run_cert(
            &root,
            false,
            &|_| Some("/fake/caddy".into()),
            &minimal_template,
            &|_, _| Ok(()),
            &|_, _| Ok(()),
            &|_, _| Ok(99),
            &move |_| {
                killed_c.store(true, Ordering::SeqCst);
            },
            &|_| None, // never finds cert → timeout
            &|_| {},
            &|_| Ok(true),
            &|_| Ok("2099-01-01".into()),
        );
        assert!(
            killed.load(Ordering::SeqCst),
            "kill_pid must be called on the timeout path"
        );
    }

    /// `kill_pid` must be called on the expired-cert path so the background Caddy is not orphaned.
    #[test]
    fn cert_expired_invokes_kill_pid() {
        let dir = TempDir::new().unwrap();
        let root = make_root(&dir);
        let cert_file = dir.path().join("fake.crt");
        std::fs::write(&cert_file, "fake-pem").unwrap();
        let cp = cert_file.clone();
        let killed = Arc::new(AtomicBool::new(false));
        let killed_c = killed.clone();
        let _ = run_cert(
            &root,
            false,
            &|_| Some("/fake/caddy".into()),
            &minimal_template,
            &|_, _| Ok(()),
            &|_, _| Ok(()),
            &|_, _| Ok(99),
            &move |_| {
                killed_c.store(true, Ordering::SeqCst);
            },
            &move |_| Some(cp.clone()), // cert found immediately
            &|_| {},
            &|_| Ok(false), // expired
            &|_| Ok("2020-01-01".into()),
        );
        assert!(
            killed.load(Ordering::SeqCst),
            "kill_pid must be called on the expired-cert path"
        );
    }
}
