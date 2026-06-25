// migrates scripts/caddy-status.sh
use std::path::Path;

use anyhow::{Result, bail};

use crate::env;

/// Pure status check logic with injected I/O.
///
/// Returns `Ok(true)` when Caddy is listening, `Ok(false)` when not (caller must exit 3).
/// Errors only on configuration / env-file problems.
///
/// `listener_probe`: given `(lan_ip, port)`, returns `true` if a listener is bound there.
pub fn check_listener(
    env_file: &Path,
    listener_probe: &dyn Fn(&str, &str) -> bool,
) -> Result<bool> {
    let domain = env::dotenv_get(env_file, "DDNS_DOMAIN")?.unwrap_or_default();
    let port = env::dotenv_get(env_file, "CADDY_PORT")?
        .ok_or_else(|| anyhow::anyhow!("missing required .env value: CADDY_PORT"))?;
    let lan_ip = env::dotenv_get(env_file, "CADDY_LAN_IP")?
        .ok_or_else(|| anyhow::anyhow!("missing required .env value: CADDY_LAN_IP"))?;

    let url = format!("https://{domain}.ddns.example:{port}");

    if listener_probe(&lan_ip, &port) {
        println!("OK: Caddy is listening on {lan_ip}:{port} ({url}).");
        Ok(true)
    } else {
        eprintln!("Caddy is not listening on {lan_ip}:{port} ({url}).");
        Ok(false)
    }
}

/// Production entry point. Returns `Ok(())` on 0, `Err` on config problems;
/// the caller (`exec`) is responsible for translating `Ok(false)` → exit 3.
pub fn exec(root: &Path) -> Result<ExitCode> {
    let env_file = root.join(".env");

    // Require `ss` on PATH.
    if which::which("ss").is_err() {
        bail!("ss not found; cannot inspect listeners.");
    }

    let listening = check_listener(&env_file, &|lan_ip, port| {
        // Run: ss -ltnH | awk '{print $4}' | grep -qx "<lan_ip>:<port>"
        let ss_out = std::process::Command::new("ss").args(["-ltnH"]).output();
        match ss_out {
            Ok(o) => {
                let target = format!("{lan_ip}:{port}");
                String::from_utf8_lossy(&o.stdout).lines().any(|line| {
                    // 4th whitespace field is the local address
                    line.split_whitespace().nth(3).unwrap_or("") == target
                })
            }
            Err(_) => false,
        }
    })?;

    Ok(if listening {
        ExitCode::Ok
    } else {
        ExitCode::NotListening
    })
}

/// Explicit exit-code enum so callers can translate without magic numbers.
pub enum ExitCode {
    Ok,
    /// Caddy is not listening — must map to process exit code 3.
    NotListening,
}

// ── tests ─────────────────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use tempfile::NamedTempFile;

    use super::*;

    fn env_with(content: &str) -> NamedTempFile {
        let mut f = NamedTempFile::new().unwrap();
        write!(f, "{content}").unwrap();
        f
    }

    #[test]
    fn status_returns_true_when_listening() {
        let f = env_with("DDNS_DOMAIN=mysapp\nCADDY_PORT=8443\nCADDY_LAN_IP=192.168.1.5\n");
        let result = check_listener(f.path(), &|_ip, _port| true).unwrap();
        assert!(result, "should be true when listener probe says yes");
    }

    #[test]
    fn status_returns_false_when_not_listening() {
        let f = env_with("DDNS_DOMAIN=mysapp\nCADDY_PORT=8443\nCADDY_LAN_IP=192.168.1.5\n");
        let result = check_listener(f.path(), &|_ip, _port| false).unwrap();
        assert!(!result, "should be false when listener probe says no");
    }

    #[test]
    fn status_errors_on_missing_port() {
        let f = env_with("DDNS_DOMAIN=mysapp\nCADDY_LAN_IP=192.168.1.5\n");
        let err = check_listener(f.path(), &|_, _| false).unwrap_err();
        assert!(
            err.to_string().contains("CADDY_PORT"),
            "error must name the missing key"
        );
    }

    #[test]
    fn status_errors_on_missing_lan_ip() {
        let f = env_with("DDNS_DOMAIN=mysapp\nCADDY_PORT=8443\n");
        let err = check_listener(f.path(), &|_, _| false).unwrap_err();
        assert!(
            err.to_string().contains("CADDY_LAN_IP"),
            "error must name the missing key"
        );
    }

    /// The probe receives the exact ip:port from .env
    #[test]
    fn status_passes_correct_ip_and_port_to_probe() {
        use std::cell::RefCell;

        let f = env_with("DDNS_DOMAIN=x\nCADDY_PORT=9000\nCADDY_LAN_IP=10.0.0.1\n");
        let received_ip = RefCell::new(String::new());
        let received_port = RefCell::new(String::new());
        let _ = check_listener(f.path(), &|ip, port| {
            *received_ip.borrow_mut() = ip.to_owned();
            *received_port.borrow_mut() = port.to_owned();
            false
        });
        assert_eq!(*received_ip.borrow(), "10.0.0.1");
        assert_eq!(*received_port.borrow(), "9000");
    }
}
