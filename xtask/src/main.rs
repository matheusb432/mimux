//! Repository automation invoked by the root `justfile`.
//!
//! Recipe bodies forward to these Rust verbs. Add commands to `cli::Command`.

use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;

mod cli;
mod env;
mod gate;
mod process;
mod sqlx_cli;
mod tailscale;
mod task;
mod verbs;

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
        cli::Command::Fmt => verbs::format::run(&root),
        cli::Command::FmtCheck => verbs::format::check(&root),
        cli::Command::Lint => verbs::lint::run(&root),
        cli::Command::Fix(args) => verbs::fix::run(&root, &args.args_extra),
        cli::Command::Check => verbs::check::exec(&root),
        cli::Command::CheckStructure => verbs::check_structure::exec(&root),
        cli::Command::Prepare { check } => verbs::prepare::exec(&root, check),
        cli::Command::TestBrowser(args) => verbs::browser::exec(&root, args.evidences),
        cli::Command::Tls(args) => verbs::tls::dispatch(&args, &root),
        cli::Command::Agent(args) => verbs::agent::dispatch(&args),
        cli::Command::Test(args) => verbs::test::exec(&root, &args),
        cli::Command::Ship(args) => verbs::ship::exec(&root, &args),
        cli::Command::Up(args) => verbs::up::exec(&root, &args),
        cli::Command::UpdateFonts => verbs::fonts::exec(&root),
        cli::Command::Tailwind => verbs::tailwind::exec(&root),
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
    process::run("noop", "true", &[])?;
    process::result("bootstrap", "PASS");
    Ok(())
}
