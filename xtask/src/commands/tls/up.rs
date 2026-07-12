//! `tls up` — expose loopback `sapp-serve` on the tailnet via `tailscale serve`.
//!
//! Replaces the former Caddy + `DDNS` bring-up: `tailscale serve` provisions a
//! managed cert for the node's `MagicDNS` name and reverse-proxies HTTPS 443 to
//! `127.0.0.1:<SAPP_PORT>` (websockets included). Pure logic is injected with the
//! three `tailscale` I/O seams so it unit-tests without a live tailnet.
use std::path::Path;

use anyhow::{Result, anyhow, bail};

use super::{HTTPS_PORT, RunServe, run_tailscale, tailscale_json};
use crate::{env, tailscale};

/// `tls up` core with injected I/O.
///
/// - `ts_status`: text of `tailscale status --json`.
/// - `serve_status`: text of `tailscale serve status --json`.
/// - `run_serve`: run `tailscale <args>`, returning `(success, combined_output)`.
pub fn run_up(
    root: &Path,
    https_port: u16,
    ts_status: &dyn Fn() -> Result<String>,
    serve_status: &dyn Fn() -> Result<String>,
    run_serve: &RunServe<'_>,
) -> Result<()> {
    let env_file = root.join(".env");
    let sapp_port = env::dotenv_get(&env_file, "SAPP_PORT")?
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("missing required .env value: SAPP_PORT"))?;

    if !tailscale::backend_running(&ts_status()?)? {
        bail!("tailscale is not running; run `tailscale up` and retry.");
    }

    let args = tailscale::serve_up_args(https_port, &sapp_port);
    let (ok, output) = run_serve(&args)?;
    if !ok {
        let lower = output.to_lowercase();
        if lower.contains("denied") || lower.contains("permission") || lower.contains("operator") {
            bail!(
                "`tailscale serve` was denied. Grant your user access once with:\n  \
                 sudo tailscale set --operator=$USER\nthen retry `just tls up`.\n{output}"
            );
        }
        bail!("`tailscale serve` failed:\n{output}");
    }

    if !tailscale::serve_active_on_port(&serve_status()?, https_port)? {
        bail!(
            "tailscale serve did not become active on :{https_port}. Enable MagicDNS and \
             HTTPS certificates in the tailnet admin console (DNS -> Enable HTTPS), then retry."
        );
    }

    let url = tailscale::self_https_url(&ts_status()?, https_port)?;
    println!("Serving: {url} -> 127.0.0.1:{sapp_port}");
    Ok(())
}

/// Production entry point — wires real `tailscale` process I/O into [`run_up`].
pub fn exec(root: &Path) -> Result<()> {
    run_up(
        root,
        HTTPS_PORT,
        &|| tailscale_json(&["status", "--json"]),
        &|| tailscale_json(&["serve", "status", "--json"]),
        &run_tailscale,
    )
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    const STATUS_RUNNING: &str =
        r#"{"BackendState":"Running","Self":{"DNSName":"box.tailnet.ts.net."}}"#;
    const SERVE_ACTIVE: &str = r#"{"TCP":{"443":{"HTTPS":true}}}"#;

    fn root_with_env(dir: &TempDir, body: &str) -> std::path::PathBuf {
        let root = dir.path().to_path_buf();
        std::fs::write(root.join(".env"), body).unwrap();
        root
    }

    #[test]
    fn errors_when_sapp_port_missing() {
        let dir = TempDir::new().unwrap();
        let root = root_with_env(&dir, "SAPP_SESSION=self\n");
        let err = run_up(
            &root,
            HTTPS_PORT,
            &|| Ok(STATUS_RUNNING.into()),
            &|| Ok(SERVE_ACTIVE.into()),
            &|_| Ok((true, String::new())),
        )
        .unwrap_err();
        assert!(err.to_string().contains("SAPP_PORT"), "got: {err}");
    }

    #[test]
    fn errors_when_backend_not_running() {
        let dir = TempDir::new().unwrap();
        let root = root_with_env(&dir, "SAPP_PORT=7681\n");
        let err = run_up(
            &root,
            HTTPS_PORT,
            &|| Ok(r#"{"BackendState":"Stopped"}"#.into()),
            &|| Ok(SERVE_ACTIVE.into()),
            &|_| Ok((true, String::new())),
        )
        .unwrap_err();
        assert!(err.to_string().contains("tailscale up"), "got: {err}");
    }

    #[test]
    fn success_passes_serve_up_args_and_returns_ok() {
        let dir = TempDir::new().unwrap();
        let root = root_with_env(&dir, "SAPP_PORT=7681\n");
        let seen: std::cell::RefCell<Vec<String>> = std::cell::RefCell::new(vec![]);
        let result = run_up(
            &root,
            HTTPS_PORT,
            &|| Ok(STATUS_RUNNING.into()),
            &|| Ok(SERVE_ACTIVE.into()),
            &|args| {
                *seen.borrow_mut() = args.to_vec();
                Ok((true, String::new()))
            },
        );
        assert!(result.is_ok(), "expected ok: {result:?}");
        assert_eq!(
            *seen.borrow(),
            vec!["serve", "--bg", "--https=443", "localhost:7681"]
        );
    }

    #[test]
    fn permission_denial_surfaces_operator_hint() {
        let dir = TempDir::new().unwrap();
        let root = root_with_env(&dir, "SAPP_PORT=7681\n");
        let err = run_up(
            &root,
            HTTPS_PORT,
            &|| Ok(STATUS_RUNNING.into()),
            &|| Ok(SERVE_ACTIVE.into()),
            &|_| Ok((false, "access denied: serve requires operator".into())),
        )
        .unwrap_err();
        assert!(err.to_string().contains("--operator"), "got: {err}");
    }

    #[test]
    fn serve_not_active_surfaces_magicdns_hint() {
        let dir = TempDir::new().unwrap();
        let root = root_with_env(&dir, "SAPP_PORT=7681\n");
        let err = run_up(
            &root,
            HTTPS_PORT,
            &|| Ok(STATUS_RUNNING.into()),
            &|| Ok("{}".into()), // serve reports nothing active
            &|_| Ok((true, String::new())),
        )
        .unwrap_err();
        assert!(err.to_string().contains("Enable HTTPS"), "got: {err}");
    }
}
