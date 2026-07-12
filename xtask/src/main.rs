//! `xtask` — this repo's embedded dev/release automation harness (see AGENTS.md).
//!
//! Invoked as `cargo run -p xtask -- <verb>` from the justfile; never installed (it is a
//! workspace member built on demand). Recipe bodies stay one-line forwarders into these verbs;
//! all automation *logic* lives here in Rust, not in shell. Add verbs to `cli::Command`.

use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;

mod cli;
mod commands;
mod env;
mod proc;
mod tailscale;

fn main() {
    if let Err(e) = run(cli::Cli::parse()) {
        eprintln!("Error: {e:#}");
        std::process::exit(1);
    }
}

/// Dispatch one parsed verb to its handler.
fn run(cli: cli::Cli) -> Result<()> {
    let root = repo_root();
    match cli.command {
        cli::Command::Bootstrap => bootstrap(),
        cli::Command::CheckStructure => commands::check_structure::exec(&root),
        cli::Command::TestBrowser => commands::browser::exec(&root.join("tests/browser")),
        cli::Command::Tls(args) => commands::tls::dispatch(&args, &root),
        cli::Command::Agent(args) => commands::agent::dispatch(&args),
        cli::Command::Test(args) => commands::test::exec(&root, &args),
        cli::Command::Ship(args) => commands::ship::exec(&root, &args),
        cli::Command::Up(args) => commands::up::exec(&root, &args),
        cli::Command::UpdateFonts => commands::fonts::exec(&root),
        cli::Command::Tailwind => commands::tailwind::exec(&root),
    }
}

/// Resolve the workspace / repository root: the parent of the xtask crate directory.
///
/// `XTASK_ROOT_OVERRIDE` is checked first — used by tests that need a hermetic temp-dir root
/// without running in the real repo (e.g. the exit-3 surface test for `tls status`).
fn repo_root() -> PathBuf {
    if let Ok(override_path) = std::env::var("XTASK_ROOT_OVERRIDE") {
        return PathBuf::from(override_path);
    }
    // CARGO_MANIFEST_DIR is set at compile time to the xtask crate's directory.
    // The repo root is one level up: xtask -> repo root.
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask must live one level below the repo root")
        .to_path_buf()
}

/// One-time dev-host setup that runs *after* the toolchain exists (deps, installs, links).
/// The toolchain install itself stays in `bootstrap.sh` (chicken-and-egg — see that file).
fn bootstrap() -> Result<()> {
    // TODO: replace with the real bring-up steps (e.g. `npm install`, fixtures, links).
    proc::run("noop", "true", &[])?;
    proc::result("bootstrap", "PASS");
    Ok(())
}
