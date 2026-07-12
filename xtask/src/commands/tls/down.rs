//! `tls down` — stop the HTTPS proxy via `tailscale serve reset`.
//!
//! v1.98 has no per-port `off`; `reset` clears the node's serve config, which is
//! correct here because this app is the node's only serve consumer.
use std::path::Path;

use anyhow::{Result, bail};

use super::{RunServe, run_tailscale};

/// `tls down` core with the injected `run_serve` seam
/// (`tailscale <args>` -> `(success, combined_output)`).
pub fn run_down(run_serve: &RunServe<'_>) -> Result<()> {
    let (ok, output) = run_serve(&["serve".into(), "reset".into()])?;
    if !ok {
        bail!("`tailscale serve reset` failed:\n{output}");
    }
    println!("Tailscale serve reset (HTTPS proxy stopped).");
    Ok(())
}

/// Production entry point — wires real `tailscale` I/O into [`run_down`].
pub fn exec(root: &Path) -> Result<()> {
    let _ = root; // serve config is node-global; the repo root is unused.
    run_down(&run_tailscale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resets_serve_and_returns_ok() {
        let seen: std::cell::RefCell<Vec<String>> = std::cell::RefCell::new(vec![]);
        let result = run_down(&|args| {
            *seen.borrow_mut() = args.to_vec();
            Ok((true, String::new()))
        });
        assert!(result.is_ok());
        assert_eq!(*seen.borrow(), vec!["serve", "reset"]);
    }

    #[test]
    fn errors_surface_tailscale_output() {
        let err = run_down(&|_| Ok((false, "boom".into()))).unwrap_err();
        assert!(err.to_string().contains("boom"), "got: {err}");
    }
}
