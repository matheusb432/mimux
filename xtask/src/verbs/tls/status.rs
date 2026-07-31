use std::path::Path;

use anyhow::Result;

use super::{HTTPS_PORT, tailscale_json};
use crate::tailscale;

pub enum ExitCode {
    Ok,
    NotServing,
}

pub fn run_status(https_port: u16, serve_status: &dyn Fn() -> Result<String>) -> Result<ExitCode> {
    if tailscale::serve_active_on_port(&serve_status()?, https_port)? {
        println!("OK: tailscale serve is exposing HTTPS on :{https_port}.");
        Ok(ExitCode::Ok)
    } else {
        eprintln!("tailscale serve is not exposing HTTPS on :{https_port}. Run `just tls up`.");
        Ok(ExitCode::NotServing)
    }
}

pub fn exec(root: &Path) -> Result<ExitCode> {
    let _ = root;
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
