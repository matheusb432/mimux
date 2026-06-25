// migrates scripts/ddns-set.sh
use std::path::Path;

use anyhow::{Result, bail};

use crate::{caddy, env};

/// Core ddns-set logic with injected HTTP GET closure.
///
/// Reads `DDNS_DOMAIN` and `DDNS_TOKEN` from `env_file` (required), takes
/// `ip_override` (`--ip` from the CLI) or falls back to `CADDY_LAN_IP`, then calls
/// `http_get` with the DDNS update URL and requires the response to be exactly `OK`.
pub fn run_ddns_set(
    env_file: &Path,
    ip_override: Option<&str>,
    http_get: &dyn Fn(&str) -> Result<String>,
) -> Result<()> {
    const REQUIRED: &[&str] = &["DDNS_DOMAIN", "DDNS_TOKEN"];
    env::dotenv_require(env_file, REQUIRED)?;

    let domain = env::dotenv_get(env_file, "DDNS_DOMAIN")?.unwrap_or_default();
    let token = env::dotenv_get(env_file, "DDNS_TOKEN")?.unwrap_or_default();

    let ip = if let Some(ip) = ip_override {
        ip.to_owned()
    } else {
        env::dotenv_get(env_file, "CADDY_LAN_IP")?.unwrap_or_default()
    };

    if ip.is_empty() {
        bail!("no IP: pass --ip <addr> or set CADDY_LAN_IP in .env.");
    }

    let url = caddy::ddns_update_url(&domain, &token, &ip);
    let resp = http_get(&url)?;
    let resp = resp
        .trim_matches(|c: char| c == '\r' || c == '\n')
        .to_owned();

    if resp != "OK" {
        bail!(
            "DDNS update returned '{}' (expected OK). Check DDNS_DOMAIN/TOKEN.",
            resp
        );
    }

    println!("DDNS: {domain}.ddns.example -> {ip} (OK)");
    Ok(())
}

/// Production entry point: reads env, shells `curl -fsS <url>`, asserts `OK`.
pub fn exec(root: &Path, ip: Option<String>) -> Result<()> {
    let env_file = root.join(".env");
    run_ddns_set(&env_file, ip.as_deref(), &|url| {
        if which::which("curl").is_err() {
            bail!("curl not found. Install curl, then rerun just ddns-set.");
        }
        let output = std::process::Command::new("curl")
            .args(["-fsS", url])
            .output()
            .map_err(|e| anyhow::anyhow!("curl failed: {e}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            bail!("curl: {}", stderr.trim());
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    })
}

// ── tests ─────────────────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    use std::{cell::RefCell, io::Write as _};

    use tempfile::NamedTempFile;

    use super::*;

    fn env_with(content: &str) -> NamedTempFile {
        let mut f = NamedTempFile::new().unwrap();
        write!(f, "{content}").unwrap();
        f
    }

    // ── ddns-set.sh: uses --ip when provided ─────────────────────────────────

    #[test]
    fn ddns_set_uses_cli_ip_when_provided() {
        let f = env_with("DDNS_DOMAIN=test-domain\nDDNS_TOKEN=tok\n");
        let called_url = RefCell::new(String::new());
        let result = run_ddns_set(f.path(), Some("1.2.3.4"), &|url| {
            *called_url.borrow_mut() = url.to_owned();
            Ok("OK".to_owned())
        });
        assert!(result.is_ok());
        assert!(
            called_url.borrow().contains("ip=1.2.3.4"),
            "URL must contain provided ip"
        );
    }

    // ── ddns-set.sh: falls back to CADDY_LAN_IP when --ip is absent ──────────

    #[test]
    fn ddns_set_falls_back_to_env_lan_ip() {
        let f =
            env_with("DDNS_DOMAIN=test-domain\nDDNS_TOKEN=tok\nCADDY_LAN_IP=192.0.2.5\n");
        let called_url = RefCell::new(String::new());
        let result = run_ddns_set(f.path(), None, &|url| {
            *called_url.borrow_mut() = url.to_owned();
            Ok("OK".to_owned())
        });
        assert!(result.is_ok());
        assert!(
            called_url.borrow().contains("ip=192.0.2.5"),
            "URL must use CADDY_LAN_IP from env"
        );
    }

    // ── ddns-set.sh: errors when no IP from either source ────────────────────

    #[test]
    fn ddns_set_errors_when_no_ip_available() {
        let f = env_with("DDNS_DOMAIN=test-domain\nDDNS_TOKEN=tok\n");
        let result = run_ddns_set(f.path(), None, &|_| Ok("OK".to_owned()));
        let err = result.unwrap_err().to_string();
        assert!(err.contains("no IP"), "error must mention no IP");
    }

    // ── ddns-set.sh: requires DDNS_TOKEN ──────────────────────────────────

    #[test]
    fn ddns_set_errors_on_missing_token() {
        let f = env_with("DDNS_DOMAIN=test-domain\n");
        let result = run_ddns_set(f.path(), Some("1.2.3.4"), &|_| Ok("OK".to_owned()));
        let err = result.unwrap_err().to_string();
        assert!(
            err.contains("DDNS_TOKEN"),
            "error must name the missing key"
        );
    }

    // ── ddns-set.sh: OK response is accepted ─────────────────────────────────

    #[test]
    fn ddns_set_accepts_ok_response() {
        let f = env_with("DDNS_DOMAIN=test-domain\nDDNS_TOKEN=tok\nCADDY_LAN_IP=1.1.1.1\n");
        let result = run_ddns_set(f.path(), None, &|_| Ok("OK".to_owned()));
        assert!(result.is_ok());
    }

    // ── ddns-set.sh: non-OK response is rejected ─────────────────────────────

    #[test]
    fn ddns_set_rejects_non_ok_response() {
        let f = env_with("DDNS_DOMAIN=test-domain\nDDNS_TOKEN=tok\nCADDY_LAN_IP=1.1.1.1\n");
        let result = run_ddns_set(f.path(), None, &|_| Ok("KO".to_owned()));
        let err = result.unwrap_err().to_string();
        assert!(
            err.contains("expected OK"),
            "error must mention expected OK"
        );
        assert!(err.contains("KO"), "error must echo the bad response");
    }

    // ── ddns-set.sh: CRLF in response is trimmed before comparison ───────────

    #[test]
    fn ddns_set_trims_crlf_from_response() {
        let f = env_with("DDNS_DOMAIN=test-domain\nDDNS_TOKEN=tok\nCADDY_LAN_IP=1.1.1.1\n");
        let result = run_ddns_set(f.path(), None, &|_| Ok("OK\r\n".to_owned()));
        assert!(result.is_ok(), "CRLF-terminated OK must be accepted");
    }

    // ── ddns-set.sh: URL includes domain, token, and ip ──────────────────────

    #[test]
    fn ddns_set_url_includes_domain_token_ip() {
        let f = env_with(
            "DDNS_DOMAIN=sample-app\nDDNS_TOKEN=tok-uuid-123\nCADDY_LAN_IP=192.0.2.8\n",
        );
        let called_url = RefCell::new(String::new());
        let _ = run_ddns_set(f.path(), None, &|url| {
            *called_url.borrow_mut() = url.to_owned();
            Ok("OK".to_owned())
        });
        let url = called_url.borrow().clone();
        assert!(url.contains("domains=sample-app"), "domain in URL");
        assert!(url.contains("token=tok-uuid-123"), "token in URL");
        assert!(url.contains("ip=192.0.2.8"), "ip in URL");
    }
}
