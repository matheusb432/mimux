//! Installs the Playwright browsers the journeys need.
//!
//! Deno runs the exact Playwright version bundled by `playwright-rs`, so browser
//! installation needs no system Node or npm. `xtask test-browser` owns the retry
//! policy; this binary performs exactly one attempt and reports it.

use anyhow::{Context as _, Result, bail};
use tokio::process::Command;

fn deno_playwright_arguments(names: &[&str]) -> Vec<String> {
    let mut arguments = vec![
        "run".to_owned(),
        "--allow-all".to_owned(),
        "--node-modules-dir=none".to_owned(),
        "--no-config".to_owned(),
        "--no-lock".to_owned(),
        format!("npm:playwright@{}", playwright_rs::PLAYWRIGHT_VERSION),
        "install".to_owned(),
    ];
    arguments.extend(names.iter().map(ToString::to_string));
    arguments
}

#[tokio::main]
async fn main() -> Result<()> {
    let requested: Vec<String> = std::env::args().skip(1).collect();
    let names: Vec<&str> = if requested.is_empty() {
        vec!["chromium"]
    } else {
        requested.iter().map(String::as_str).collect()
    };

    let status = Command::new("deno")
        .args(deno_playwright_arguments(&names))
        .status()
        .await
        .context("launching Playwright through Deno")?;
    if !status.success() {
        bail!("Playwright browser installation failed with {status}");
    }

    println!("playwright browsers installed: {}", names.join(", "));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installer_uses_deno_and_the_driver_playwright_version() {
        let arguments = deno_playwright_arguments(&["webkit"]);

        assert_eq!(
            arguments,
            [
                "run".to_owned(),
                "--allow-all".to_owned(),
                "--node-modules-dir=none".to_owned(),
                "--no-config".to_owned(),
                "--no-lock".to_owned(),
                format!("npm:playwright@{}", playwright_rs::PLAYWRIGHT_VERSION),
                "install".to_owned(),
                "webkit".to_owned(),
            ]
        );
        assert!(!arguments.iter().any(|argument| argument == "--with-deps"));
    }
}
