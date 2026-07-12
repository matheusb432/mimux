//! Pure `tailscale serve` CLI helpers: build argv and parse `tailscale` JSON.
//!
//! No process I/O lives here — callers inject the command runner (see
//! `commands::tls`), so these functions unit-test against captured JSON fixtures
//! without a live tailnet. The verbs drive `tailscale serve` to expose the
//! loopback `sapp-serve` on the node's `MagicDNS` name with an auto-provisioned cert.

use anyhow::{Context as _, Result, bail};
use serde_json::Value;

/// Argv for a background HTTPS reverse proxy: `https_port` → `localhost:<sapp_port>`.
///
/// Renders `serve --bg --https=<port> localhost:<sapp_port>`, which `tailscale`
/// serves on the node's tailnet name with a managed Let's Encrypt certificate.
pub fn serve_up_args(https_port: u16, sapp_port: &str) -> Vec<String> {
    vec![
        "serve".into(),
        "--bg".into(),
        format!("--https={https_port}"),
        format!("localhost:{sapp_port}"),
    ]
}

/// True when `tailscale serve status --json` has a TCP handler on `https_port`.
///
/// An idle node returns `{}`; an active one carries `{"TCP":{"443":{…}}, …}`.
pub fn serve_active_on_port(serve_status_json: &str, https_port: u16) -> Result<bool> {
    let v: Value = serde_json::from_str(serve_status_json)
        .context("parsing `tailscale serve status --json`")?;
    Ok(v.get("TCP")
        .and_then(Value::as_object)
        .is_some_and(|tcp| tcp.contains_key(&https_port.to_string())))
}

/// True when `tailscale status --json` reports `BackendState == "Running"`
/// (the daemon is up and the node is connected to the tailnet).
pub fn backend_running(status_json: &str) -> Result<bool> {
    let v: Value =
        serde_json::from_str(status_json).context("parsing `tailscale status --json`")?;
    Ok(v.get("BackendState").and_then(Value::as_str) == Some("Running"))
}

/// Build the phone URL from `Self.DNSName` in `tailscale status --json`.
///
/// The DNS name carries a trailing dot (`host.tailnet.ts.net.`) which is
/// stripped; the `:port` suffix is omitted for the canonical 443.
pub fn self_https_url(status_json: &str, https_port: u16) -> Result<String> {
    let v: Value =
        serde_json::from_str(status_json).context("parsing `tailscale status --json`")?;
    let host = v
        .get("Self")
        .and_then(|s| s.get("DNSName"))
        .and_then(Value::as_str)
        .map(|s| s.trim_end_matches('.'))
        .filter(|s| !s.is_empty());
    let Some(host) = host else {
        bail!("tailscale status has no Self.DNSName; is MagicDNS enabled and the node online?");
    };
    Ok(if https_port == 443 {
        format!("https://{host}")
    } else {
        format!("https://{host}:{https_port}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serve_up_args_renders_bg_https_localhost() {
        assert_eq!(
            serve_up_args(443, "7681"),
            vec!["serve", "--bg", "--https=443", "localhost:7681"]
        );
    }

    #[test]
    fn serve_active_false_when_idle() {
        assert!(!serve_active_on_port("{}", 443).unwrap());
    }

    #[test]
    fn serve_active_true_when_port_present() {
        let json = r#"{"TCP":{"443":{"HTTPS":true}},"Web":{"h:443":{}}}"#;
        assert!(serve_active_on_port(json, 443).unwrap());
    }

    #[test]
    fn serve_active_false_for_other_port() {
        let json = r#"{"TCP":{"8443":{"HTTPS":true}}}"#;
        assert!(!serve_active_on_port(json, 443).unwrap());
    }

    #[test]
    fn backend_running_true_when_running() {
        assert!(backend_running(r#"{"BackendState":"Running","Self":{}}"#).unwrap());
    }

    #[test]
    fn backend_running_false_when_stopped() {
        assert!(!backend_running(r#"{"BackendState":"Stopped"}"#).unwrap());
    }

    #[test]
    fn self_https_url_strips_dot_and_omits_443() {
        let json = r#"{"Self":{"DNSName":"desk.tail1234.ts.net."}}"#;
        assert_eq!(
            self_https_url(json, 443).unwrap(),
            "https://desk.tail1234.ts.net"
        );
    }

    #[test]
    fn self_https_url_appends_nondefault_port() {
        let json = r#"{"Self":{"DNSName":"desk.tail1234.ts.net."}}"#;
        assert_eq!(
            self_https_url(json, 8443).unwrap(),
            "https://desk.tail1234.ts.net:8443"
        );
    }

    #[test]
    fn self_https_url_errors_on_missing_dns_name() {
        let err = self_https_url(r#"{"Self":{}}"#, 443).unwrap_err();
        assert!(err.to_string().contains("DNSName"), "got: {err}");
    }
}
