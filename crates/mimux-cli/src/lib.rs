//! Installed Mimux command-line process root.

use std::io::Write as _;

use clap::Parser as _;

mod app;
mod cli;
mod config;
mod connections;
mod data;
mod error;
mod host_credential;
mod lifecycle;
mod output;
mod process;
mod project;
mod server;
mod tailscale;

/// Parses and runs the installed `mimux` command, then exits with its documented status code.
pub fn main() {
    let outcome = app::run(cli::Cli::parse());
    if let Err(error) = write_outcome(&outcome) {
        eprintln!("mimux: writing command output failed: {error}");
        std::process::exit(output::ExitCode::Unexpected.value());
    }
    std::process::exit(outcome.code.value());
}

fn write_outcome(outcome: &output::Outcome) -> std::io::Result<()> {
    std::io::stdout()
        .lock()
        .write_all(outcome.stdout.as_bytes())?;
    std::io::stderr()
        .lock()
        .write_all(outcome.stderr.as_bytes())
}
