//! Installs matching browser binaries through the bundled Playwright driver.

use anyhow::Result;
use mimux_browser_benchmarks::browser::Engine;

#[tokio::main]
async fn main() -> Result<()> {
    let requested = std::env::args().skip(1).collect::<Vec<_>>();
    let engines = if requested.is_empty() {
        vec![Engine::from_env()?]
    } else {
        requested
            .iter()
            .map(|name| name.parse())
            .collect::<Result<Vec<Engine>>>()?
    };
    let names = engines
        .iter()
        .map(|engine| engine.name())
        .collect::<Vec<_>>();
    playwright_rs::install_browsers(Some(&names)).await?;
    println!("Playwright browsers installed: {}", names.join(", "));
    Ok(())
}
