// Agent subcommand group — migrates scripts/codex-phone-profile.sh,
// scripts/codex-profile.lib.sh (SSH-0033) and scripts/sapp-shim.sh,
// scripts/sapp-shim.lib.sh (SSH-0033 / R1d).
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use clap::Subcommand;

pub mod codex;
pub mod shim;

/// Agent-stack management verbs.
#[derive(Subcommand)]
pub enum AgentCommand {
    /// Apply the hardened phone profile to ~/.codex (approval_policy + sandbox_mode).
    CodexProfile,
    /// Watch for a new Claude transcript, launch the wrapped agent, and expose the transcript.
    Shim(shim::ShimArgs),
}

/// Arguments wrapper for the `agent` subcommand group.
#[derive(clap::Args)]
pub struct AgentArgs {
    #[command(subcommand)]
    pub command: AgentCommand,
}

/// Dispatch an `AgentCommand` to its handler.
pub fn dispatch(args: AgentArgs, repo_root: &Path) -> Result<()> {
    match args.command {
        AgentCommand::CodexProfile => codex::exec(&codex_home_dir()?),
        AgentCommand::Shim(shim_args) => shim::exec(&shim_args, repo_root),
    }
}

/// Resolve the codex config directory.
///
/// `CODEX_HOME` overrides the default `$HOME/.codex` — used by integration tests to
/// inject a temp dir without touching the real `~/.codex`.
fn codex_home_dir() -> Result<PathBuf> {
    if let Ok(h) = std::env::var("CODEX_HOME") {
        return Ok(PathBuf::from(h));
    }
    let home = std::env::var("HOME").context("HOME env not set")?;
    Ok(PathBuf::from(home).join(".codex"))
}
