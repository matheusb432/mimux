//! `tls status` — is `tailscale serve` exposing HTTPS on the tailnet name?
//!
//! Exits 0 when a handler is active on `HTTPS_PORT`, 3 when not (the caller in
//! `mod.rs` maps [`ExitCode::NotServing`] to `process::exit(3)`). Pure logic is
//! injected with the `serve status` seam so it unit-tests without a live tailnet.
use std::path::Path;

use anyhow::Result;

use super::{HTTPS_PORT, tailscale_json};
use crate::tailscale;

/// Explicit exit-code enum so callers translate without magic numbers.
pub enum ExitCode {
    Ok,
    /// `tailscale serve` is not exposing `HTTPS_PORT` — must map to exit code 3.
    NotServing,
}

/// `tls status` core with injected I/O.
///
/// `serve_status`: text of `tailscale serve status --json`.
pub fn run_status(https_port: u16, serve_status: &dyn Fn() -> Result<String>) -> Result<ExitCode> {
    if tailscale::serve_active_on_port(&serve_status()?, https_port)? {
        println!("OK: tailscale serve is exposing HTTPS on :{https_port}.");
        Ok(ExitCode::Ok)
    } else {
        eprintln!("tailscale serve is not exposing HTTPS on :{https_port}. Run `just tls up`.");
        Ok(ExitCode::NotServing)
    }
}

/// Production entry point — wires real `tailscale` I/O into [`run_status`].
pub fn exec(root: &Path) -> Result<ExitCode> {
    let _ = root; // status is node-global; the repo root is unused.
    run_status(HTTPS_PORT, &|| {
        tailscale_json(&["serve", "status", "--json"])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn not_serving_when_idle() {
        let code = run_status(HTTPS_PORT, &|| Ok("{}".into())).unwrap();
        assert!(matches!(code, ExitCode::NotServing));
    }

    #[test]
    fn ok_when_port_active() {
        let code = run_status(HTTPS_PORT, &|| {
            Ok(r#"{"TCP":{"443":{"HTTPS":true}}}"#.into())
        })
        .unwrap();
        assert!(matches!(code, ExitCode::Ok));
    }
}
