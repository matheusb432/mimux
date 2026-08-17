use clap::{Parser, Subcommand};

use crate::verbs::{bench::BenchArguments, bench_browser::BenchBrowserArguments, tls::TlsArgs};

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
    /// Enforce workspace crate placement and dependency direction.
    CheckStructure,
    /// Check the dynamic top-level shared library package set natively and for wasm.
    #[command(hide = true)]
    CheckSharedLibraries,
    /// Refresh or check the committed `SQLx` query cache.
    Prepare {
        /// Verify cache drift without rewriting committed metadata.
        #[arg(long)]
        check: bool,
    },
    /// Run browser smoke tests on chromium and webkit.
    TestBrowser(TestBrowserArgs),
    /// Manage tailnet HTTPS with Tailscale Serve.
    Tls(TlsArgs),
    /// Run non-E2E workspace tests by default, browser tests, or both.
    Test(TestArgs),
    /// Run named Rust Criterion terminal benchmarks.
    Bench(BenchArguments),
    /// Measure the vendored xterm renderer in a Playwright browser.
    BenchBrowser(BenchBrowserArguments),
    /// Run the release gate, rebuild, and verify the tailnet URL.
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
#[allow(
    clippy::struct_excessive_bools,
    reason = "one field per command-line switch; clap owns the shape"
)]
#[command(args_conflicts_with_subcommands = true)]
pub struct TestArgs {
    #[command(subcommand)]
    pub command: Option<TestCommand>,
    /// Run browser smoke tests only.
    #[arg(long, conflicts_with = "all")]
    pub e2e: bool,
    /// Run host and browser tests.
    #[arg(long, conflicts_with = "e2e")]
    pub all: bool,
    /// Keep screenshots for passing browser specs.
    #[arg(long)]
    pub evidences: bool,
    /// Stream test output while retaining logs.
    #[arg(long)]
    pub verbose: bool,
    /// Emit one JSON test report to stdout.
    #[arg(long)]
    pub json: bool,
    /// Extra cargo test arguments; package selectors replace the default workspace scope.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    pub cargo_arguments: Vec<String>,
}

#[derive(Subcommand)]
pub enum TestCommand {
    /// Collect workspace test coverage by default with cargo-llvm-cov.
    Coverage(TestCoverageArguments),
}

#[derive(clap::Args)]
#[command(disable_help_flag = true)]
pub struct TestCoverageArguments {
    /// Extra cargo-llvm-cov arguments; output defaults to --quiet when unspecified.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    pub arguments_extra: Vec<String>,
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
