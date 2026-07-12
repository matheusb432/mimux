//! Command-line surface for sapp-serve. Bare invocation (no subcommand)
//! serves — that back-compat matters: `crates/server/tests/ws_stream.rs` and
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
    /// Port (default: $`SAPP_PORT`, then 7681).
    #[arg(long)]
    pub port: Option<u16>,
    /// Interface to bind. MUST be loopback in Phase 0 (no tunnel).
    #[arg(long, default_value = "127.0.0.1")]
    pub interface: IpAddr,
    /// Mirror mode: attach-or-create this one zellij session instead of the picker.
    #[arg(long, conflicts_with = "hermetic")]
    pub attach: Option<String>,
    /// zellij executable. Explicit value wins in any build profile; the
    /// silent default is `zellij` in release and the null adapter in debug.
    #[arg(long, conflicts_with = "hermetic")]
    pub zellij: Option<String>,
    /// loom executable (repo manifest source for the terminal picker).
    /// Same explicit-wins rule as `--zellij`.
    #[arg(long, conflicts_with = "hermetic")]
    pub loom: Option<String>,
    /// Hermetic dev mode: repo-local scratch state/config under
    /// `.run/dev-state/` plus null zellij/loom adapters. What `just up` runs.
    #[arg(long)]
    pub hermetic: bool,
    /// Explicit state root; overrides XDG and build-profile defaults.
    #[arg(long, value_name = "DIR", conflicts_with = "hermetic")]
    pub state_dir: Option<std::path::PathBuf>,
}

/// One of the three Claude Code hook events sapp-serve tracks. Variant names
/// render kebab-case via clap, matching the `sapp-serve hook <event>` command
/// line registered in `~/.claude/settings.json` (see
/// docs/planning/specs/2026-07-01-ssh-0038-agent-session-tracking-design.md).
#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
#[value(rename_all = "kebab-case")]
pub enum HookEvent {
    SessionStart,
    Stop,
    SessionEnd,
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
    /// Claude Code hook entry point: reads the event JSON from stdin, updates
    /// the tracked-agents store, and always exits 0 — must never block or
    /// fail the agent's turn.
    Hook {
        #[arg(value_enum)]
        event: HookEvent,
    },
}

/// Flags for `up`.
#[derive(Args, Debug)]
pub struct UpArgs {
    /// Port (default: $`SAPP_PORT` from env or .env, then 7681).
    #[arg(long)]
    pub port: Option<u16>,
    /// Mirror mode: attach this one zellij session (default: $`SAPP_SESSION` if set).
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

    #[test]
    fn loom_defaults_and_overrides() {
        let def = Cli::try_parse_from(["sapp-serve"]).unwrap();
        assert_eq!(def.serve.loom, None);
        let ovr = Cli::try_parse_from(["sapp-serve", "--loom", "/usr/bin/loom"]).unwrap();
        assert_eq!(ovr.serve.loom, Some("/usr/bin/loom".into()));
    }

    #[test]
    fn hermetic_and_state_dir_parse() {
        let c = Cli::try_parse_from(["sapp-serve", "--hermetic"]).unwrap();
        assert!(c.serve.hermetic);
        let c = Cli::try_parse_from(["sapp-serve", "--state-dir", "/tmp/s"]).unwrap();
        assert_eq!(c.serve.state_dir, Some(std::path::PathBuf::from("/tmp/s")));
    }

    #[test]
    fn hermetic_conflicts_with_explicit_backends_and_state_dir() {
        for extra in [
            ["--zellij", "/bin/true"],
            ["--loom", "/bin/true"],
            ["--state-dir", "/tmp/s"],
            ["--attach", "somesession"],
        ] {
            let args = ["sapp-serve", "--hermetic", extra[0], extra[1]];
            assert!(
                Cli::try_parse_from(args).is_err(),
                "{extra:?} must conflict"
            );
        }
    }

    #[test]
    fn hook_parses_each_event_kebab_case() {
        for (arg, expect) in [
            ("session-start", HookEvent::SessionStart),
            ("stop", HookEvent::Stop),
            ("session-end", HookEvent::SessionEnd),
        ] {
            let c = Cli::try_parse_from(["sapp-serve", "hook", arg]).unwrap();
            assert!(matches!(c.cmd, Some(Cmd::Hook { event }) if event == expect));
        }
    }
}
