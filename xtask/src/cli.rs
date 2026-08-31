use clap::{Parser, Subcommand};

use crate::verbs::{bench::BenchArguments, bench_browser::BenchBrowserArguments};

/// Repository automation.
#[derive(Parser)]
#[command(version, about = "repository automation")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// Build the frontend before the backend server that embeds it.
    Build(BuildArgs),
    /// Enforce workspace crate roles and dependency direction.
    CheckStructure,
    /// Check the shared library package set natively and for wasm.
    #[command(hide = true)]
    CheckSharedLibraries,
    /// Refresh or check the committed SQLite schema snapshot.
    Schema {
        /// Verify schema drift without rewriting the snapshot.
        #[arg(long)]
        check: bool,
    },
    /// Create and migrate the disposable database used by online SQL compilation.
    DatabaseSetup,
    /// Apply migrations to the platform application database.
    Migrate,
    /// Run browser smoke tests on chromium and webkit.
    TestBrowser(TestBrowserArgs),
    /// Run named Rust Criterion terminal benchmarks.
    Bench(BenchArguments),
    /// Measure the vendored xterm renderer in a Playwright browser.
    BenchBrowser(BenchBrowserArguments),
    /// Run the release gate, rebuild, and deploy the loopback server.
    Ship(ShipArgs),
    /// Run the hot-reloading hermetic development server.
    Up(UpArgs),
    /// Regenerate the embedded Maple Mono font assets.
    UpdateFonts,
    /// Compile the client stylesheet with the pinned Tailwind CLI.
    Tailwind,
    /// Rasterize the hand-authored PWA SVG icon into its committed PNG derivatives.
    Icons,
}

#[derive(clap::Args)]
pub struct BuildArgs {
    /// Build both halves with release optimizations.
    #[arg(long)]
    pub release: bool,
}

#[derive(clap::Args)]
pub struct TestBrowserArgs {
    /// Keep a screenshot for every spec, passing or failing.
    #[arg(long)]
    pub evidences: bool,
    /// List the selected browser journeys without installing or running them.
    #[arg(long)]
    pub list: bool,
}

#[derive(clap::Args)]
pub struct ShipArgs {
    /// Skip the check and test preflight.
    #[arg(short = 'f', long)]
    pub force: bool,
}

#[derive(clap::Args)]
pub struct UpArgs {
    /// Build and run both halves in release mode.
    #[arg(short = 'r', long)]
    pub release: bool,
}
