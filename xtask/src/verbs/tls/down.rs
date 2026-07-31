use std::path::Path;

use anyhow::{Result, bail};

use super::{RunServe, run_tailscale};

pub fn run_down(run_serve: &RunServe<'_>) -> Result<()> {
    let (ok, output) = run_serve(&["serve".into(), "reset".into()])?;
    if !ok {
        bail!("`tailscale serve reset` failed:\n{output}");
    }
    println!("Tailscale serve reset (HTTPS proxy stopped).");
    Ok(())
}

pub fn exec(root: &Path) -> Result<()> {
    let _ = root;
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
