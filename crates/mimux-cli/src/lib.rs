//! Installed Mimux command-line process root.

use std::io::Write as _;

use clap::Parser as _;

mod agents;
mod app;
mod apps;
mod ask;
mod cli;
mod config;
mod connections;
mod data;
mod demo;
mod doctor;
mod error;
mod file;
mod forward;
#[cfg(target_os = "linux")]
mod gui;
mod json;
mod lifecycle;
mod machine_name;
mod monitor;
mod output;
mod phone_card;
mod process;
mod profile;
mod project;
mod push;
mod rpc;
mod server;
mod settings;
mod stdio_frames;
mod tailscale;
mod terminal;
#[cfg(unix)]
mod tmux;
mod uninstall;
#[cfg(any(target_os = "linux", windows))]
mod update;
mod wake;
mod workspace;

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
