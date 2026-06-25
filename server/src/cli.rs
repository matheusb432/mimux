//! Command-line surface for sapp-serve. Bare invocation (no subcommand)
//! serves — that back-compat matters: server/tests/ws_stream.rs and
//! tests/browser/r2-app.mjs spawn `sapp-serve --interface … --port …`.

use std::net::IpAddr;

use clap::{Args, Parser, Subcommand};

/// Top-level CLI: an optional op-layer subcommand over the flat serve flags.
#[derive(Parser, Debug)]
#[command(
    name = "sapp-serve",
    about = "Phase 0 PTY web bridge for mimux"
)]
pub struct Cli {
    #[command(subcommand)]
    pub cmd: Option<Cmd>,
    #[command(flatten)]
    pub serve: ServeArgs,
}

/// Flags for serve mode (the bare, no-subcommand invocation).
#[derive(Args, Debug)]
pub struct ServeArgs {
    /// Port (default: $SAPP_PORT, then 7681).
    #[arg(long)]
    pub port: Option<u16>,
    /// Interface to bind. MUST be loopback in Phase 0 (no tunnel).
    #[arg(long, default_value = "127.0.0.1")]
    pub interface: IpAddr,
    /// Mirror mode: attach-or-create this one zellij session instead of the picker.
    #[arg(long)]
    pub attach: Option<String>,
    /// zellij executable.
    #[arg(long, default_value = "zellij")]
    pub zellij: String,
}

/// The op-layer subcommands that replaced scripts/up|down|status|psmux-pick.ps1.
#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// Start sapp-serve detached on loopback, verify it listens, write .run/serve.pid.
    Up(UpArgs),
    /// Stop the sapp-serve started by `up` (reads .run/serve.pid).
    Down,
    /// Loopback assertion + zellij session list. --json for machine output.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Interactive zellij session picker (the per-connection child in multiplex mode).
    Pick,
}

/// Flags for `up`.
#[derive(Args, Debug)]
pub struct UpArgs {
    /// Port (default: $SAPP_PORT from env or .env, then 7681).
    #[arg(long)]
    pub port: Option<u16>,
    /// Mirror mode: attach this one zellij session (default: $SAPP_SESSION if set).
    #[arg(long)]
    pub attach: Option<String>,
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[test]
    fn bare_invocation_is_serve() {
        let c = Cli::try_parse_from(["sapp-serve", "--interface", "127.0.0.1", "--port", "7777"])
            .unwrap();
        assert!(c.cmd.is_none());
        assert_eq!(c.serve.port, Some(7777));
    }

    #[test]
    fn up_parses_with_port() {
        let c = Cli::try_parse_from(["sapp-serve", "up", "--port", "7777"]).unwrap();
        match c.cmd {
            Some(Cmd::Up(a)) => assert_eq!(a.port, Some(7777)),
            other => panic!("expected Up, got {other:?}"),
        }
    }

    #[test]
    fn status_takes_json_flag() {
        let c = Cli::try_parse_from(["sapp-serve", "status", "--json"]).unwrap();
        assert!(matches!(c.cmd, Some(Cmd::Status { json: true })));
    }

    #[test]
    fn down_and_pick_parse() {
        assert!(matches!(
            Cli::try_parse_from(["sapp-serve", "down"]).unwrap().cmd,
            Some(Cmd::Down)
        ));
        assert!(matches!(
            Cli::try_parse_from(["sapp-serve", "pick"]).unwrap().cmd,
            Some(Cmd::Pick)
        ));
    }
}
