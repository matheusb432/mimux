//! Command-line interface for serving the application and managing a detached server.
//!
//! Bare invocation remains serve mode because integration and browser tests pass serve flags
//! without a subcommand.

use std::net::IpAddr;

use clap::{Args, Parser, Subcommand, ValueEnum};

/// Selects the terminal multiplexer adapter.
///
/// # Examples
///
/// ```
/// use mimux_serve::cli::MultiplexerKind;
///
/// assert_eq!(MultiplexerKind::Tmux.as_str(), "tmux");
/// assert_eq!(MultiplexerKind::Zellij.as_str(), "zellij");
/// ```
#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum MultiplexerKind {
    Tmux,
    Zellij,
}

impl MultiplexerKind {
    /// Returns the exact command-line value for this driver.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tmux => "tmux",
            Self::Zellij => "zellij",
        }
    }
}

/// Parses serve flags or an operational subcommand.
#[derive(Parser, Debug)]
#[command(
    name = "mimux-serve",
    about = "Loopback HTTP and terminal WebSocket server for Mimux"
)]
pub struct Cli {
    #[command(subcommand)]
    pub cmd: Option<Cmd>,
    #[command(flatten)]
    pub serve: ServeArgs,
}

/// Configures serve mode.
#[derive(Args, Debug)]
pub struct ServeArgs {
    /// Port. Defaults to `MIMUX_PORT`, then 7681.
    #[arg(long)]
    pub port: Option<u16>,
    /// Interface to bind. Only loopback addresses are accepted.
    #[arg(long, default_value = "127.0.0.1")]
    pub interface: IpAddr,
    /// Fixed multiplexer session for fallback WebSocket connections, created if absent.
    #[arg(long, conflicts_with = "hermetic")]
    pub attach: Option<String>,
    /// Multiplexer driver. Defaults to tmux in release and the null adapter in debug.
    #[arg(long, value_enum, global = true, conflicts_with = "hermetic")]
    pub mux: Option<MultiplexerKind>,
    /// loom executable used to resolve project-backed terminal tabs.
    #[arg(long, conflicts_with = "hermetic")]
    pub loom: Option<String>,
    /// Uses `.run/dev-state/` configuration and null multiplexer and loom adapters.
    #[arg(long, global = true)]
    pub hermetic: bool,
}

/// Selects a detached-server operation.
#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// Starts the server on loopback and records its PID after it accepts connections.
    Up(UpArgs),
    /// Stops the server recorded in `.run/serve.pid`.
    Down,
    /// Reports listener, PID, and multiplexer status.
    Status {
        /// Emits JSON instead of human-readable text.
        #[arg(long)]
        json: bool,
    },
    /// Runs the interactive multiplexer session picker.
    Pick(PickArgs),
}

/// Flags for `up`.
#[derive(Args, Debug)]
pub struct UpArgs {
    /// Port. Defaults to `MIMUX_PORT` from the environment or `.env`, then 7681.
    #[arg(long)]
    pub port: Option<u16>,
    /// Fixed fallback multiplexer session. Defaults to `MIMUX_SESSION` when set.
    #[arg(long)]
    pub attach: Option<String>,
}

/// Configures the interactive multiplexer picker.
#[derive(Args, Debug)]
pub struct PickArgs {
    /// Attaches or creates this session immediately instead of opening the menu.
    #[arg(long)]
    pub attach: Option<String>,
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[test]
    fn bare_invocation_is_serve() {
        let c = Cli::try_parse_from(["mimux-serve", "--interface", "127.0.0.1", "--port", "7777"])
            .unwrap();
        assert!(c.cmd.is_none());
        assert_eq!(c.serve.port, Some(7777));
    }

    #[test]
    fn up_parses_with_port() {
        let c = Cli::try_parse_from(["mimux-serve", "up", "--port", "7777"]).unwrap();
        match c.cmd {
            Some(Cmd::Up(a)) => assert_eq!(a.port, Some(7777)),
            other => panic!("expected Up, got {other:?}"),
        }
    }

    #[test]
    fn up_parses_with_the_mimux_executable_name() {
        assert!(Cli::try_parse_from(["mimux-serve", "up", "--port", "7777"]).is_ok());
    }

    #[test]
    fn status_takes_json_flag() {
        let c = Cli::try_parse_from(["mimux-serve", "status", "--json"]).unwrap();
        assert!(matches!(c.cmd, Some(Cmd::Status { json: true })));
    }

    #[test]
    fn down_and_pick_parse() {
        assert!(matches!(
            Cli::try_parse_from(["mimux-serve", "down"]).unwrap().cmd,
            Some(Cmd::Down)
        ));
        assert!(matches!(
            Cli::try_parse_from(["mimux-serve", "pick"]).unwrap().cmd,
            Some(Cmd::Pick(PickArgs { attach: None }))
        ));
    }

    #[test]
    fn pick_accepts_one_fixed_session() {
        let cli = Cli::try_parse_from(["mimux-serve", "--mux", "tmux", "pick", "--attach", "work"])
            .unwrap();

        assert!(matches!(
            cli.cmd,
            Some(Cmd::Pick(PickArgs { attach: Some(ref name) })) if name == "work"
        ));
    }

    #[test]
    fn loom_defaults_and_overrides() {
        let def = Cli::try_parse_from(["mimux-serve"]).unwrap();
        assert_eq!(def.serve.loom, None);
        let ovr = Cli::try_parse_from(["mimux-serve", "--loom", "/usr/bin/loom"]).unwrap();
        assert_eq!(ovr.serve.loom, Some("/usr/bin/loom".into()));
    }

    #[test]
    fn mux_accepts_supported_drivers_and_rejects_unknown_values() {
        let tmux = Cli::try_parse_from(["mimux-serve", "--mux", "tmux"]).unwrap();
        assert_eq!(tmux.serve.mux, Some(MultiplexerKind::Tmux));

        let zellij = Cli::try_parse_from(["mimux-serve", "--mux", "zellij"]).unwrap();
        assert_eq!(zellij.serve.mux, Some(MultiplexerKind::Zellij));

        let operational =
            Cli::try_parse_from(["mimux-serve", "status", "--mux", "zellij"]).unwrap();
        assert_eq!(operational.serve.mux, Some(MultiplexerKind::Zellij));

        assert!(Cli::try_parse_from(["mimux-serve", "--mux", "screen"]).is_err());
        assert!(Cli::try_parse_from(["mimux-serve", "--zellij", "/bin/true"]).is_err());
    }

    #[test]
    fn hermetic_parses() {
        let c = Cli::try_parse_from(["mimux-serve", "--hermetic"]).unwrap();
        assert!(c.serve.hermetic);
    }

    #[test]
    fn hermetic_conflicts_with_explicit_backends_and_attach() {
        for extra in [
            ["--mux", "tmux"],
            ["--loom", "/bin/true"],
            ["--attach", "somesession"],
        ] {
            let args = ["mimux-serve", "--hermetic", extra[0], extra[1]];
            assert!(
                Cli::try_parse_from(args).is_err(),
                "{extra:?} must conflict"
            );
        }
    }
}
