//! Installs the Playwright browsers the smokes need.
//!
//! `playwright-rs` drives its own bundled Node binary, so this replaces the
//! `npm install` plus `npx playwright install` pair and leaves the repository
//! with no Node or npm prerequisite. `xtask test-browser` owns the retry
//! policy; this binary performs exactly one attempt and reports it.

use anyhow::{Context as _, Result};

#[tokio::main]
async fn main() -> Result<()> {
    let requested: Vec<String> = std::env::args().skip(1).collect();
    let names: Vec<&str> = if requested.is_empty() {
        vec!["chromium"]
    } else {
        requested.iter().map(String::as_str).collect()
    };

    playwright_rs::install_browsers(Some(&names))
        .await
        .with_context(|| format!("installing playwright browsers {names:?}"))?;

    println!("playwright browsers installed: {}", names.join(", "));
    Ok(())
}
