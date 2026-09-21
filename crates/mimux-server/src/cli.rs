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
/// use mimux_server::cli::MultiplexerKind;
///
/// assert_eq!(MultiplexerKind::Tmux.as_str(), "tmux");
/// ```
#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum MultiplexerKind {
    Tmux,
}

impl MultiplexerKind {
    /// Returns the exact command-line value for this driver.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tmux => "tmux",
        }
    }
}

/// Parses serve flags or an operational subcommand.
#[derive(Parser, Debug)]
#[command(
    name = "mimux-server",
    version,
    about = "Loopback gRPC and terminal WebTransport server for Mimux"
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
    /// UDP interface for WebTransport. Defaults to IPv4 and IPv6 on all interfaces.
    #[arg(long, default_value = "::")]
    pub webtransport_interface: IpAddr,
    /// UDP port for WebTransport. Defaults to the HTTP listener port.
    #[arg(long)]
    pub webtransport_port: Option<u16>,
    /// Multiplexer override. Without it, the persisted global terminal setting is used.
    #[arg(long, value_enum, global = true, conflicts_with = "hermetic")]
    pub mux: Option<MultiplexerKind>,
    /// Uses `.run/dev-state/` configuration and null multiplexer and project adapters.
    #[arg(long, global = true)]
    pub hermetic: bool,
}

/// Selects a detached-server operation.
#[derive(Subcommand, Debug)]
pub enum Cmd {
    Connections(crate::connections::command::ConnectionArgs),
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
    /// Port. Defaults to `MIMUX_PORT` from the environment, then 7681.
    #[arg(long)]
    pub port: Option<u16>,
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
        let c = Cli::try_parse_from(["mimux-server", "--interface", "127.0.0.1", "--port", "7777"])
            .unwrap();
        assert!(c.cmd.is_none());
        assert_eq!(c.serve.port, Some(7777));
    }

    #[test]
    fn up_parses_with_port() {
        let c = Cli::try_parse_from(["mimux-server", "up", "--port", "7777"]).unwrap();
        let port = match c.cmd {
            Some(Cmd::Up(arguments)) => Some(arguments.port),
            _ => None,
        }
        .unwrap();
        assert_eq!(port, Some(7777));
    }

    #[test]
    fn up_parses_with_the_mimux_executable_name() {
        assert!(Cli::try_parse_from(["mimux-server", "up", "--port", "7777"]).is_ok());
    }

    #[test]
    fn status_takes_json_flag() {
        let c = Cli::try_parse_from(["mimux-server", "status", "--json"]).unwrap();
        assert!(matches!(c.cmd, Some(Cmd::Status { json: true })));
    }

    #[test]
    fn down_and_pick_parse() {
        assert!(matches!(
            Cli::try_parse_from(["mimux-server", "down"]).unwrap().cmd,
            Some(Cmd::Down)
        ));
        assert!(matches!(
            Cli::try_parse_from(["mimux-server", "pick"]).unwrap().cmd,
            Some(Cmd::Pick(PickArgs { attach: None }))
        ));
    }

    #[test]
    fn pick_accepts_one_fixed_session() {
        let cli =
            Cli::try_parse_from(["mimux-server", "--mux", "tmux", "pick", "--attach", "work"])
                .unwrap();

        assert!(matches!(
            cli.cmd,
            Some(Cmd::Pick(PickArgs { attach: Some(ref name) })) if name == "work"
        ));
    }

    #[test]
    fn mux_accepts_tmux_and_rejects_unknown_values() {
        let tmux = Cli::try_parse_from(["mimux-server", "--mux", "tmux"]).unwrap();
        assert_eq!(tmux.serve.mux, Some(MultiplexerKind::Tmux));

        assert!(Cli::try_parse_from(["mimux-server", "--mux", "screen"]).is_err());
    }

    #[test]
    fn hermetic_parses() {
        let c = Cli::try_parse_from(["mimux-server", "--hermetic"]).unwrap();
        assert!(c.serve.hermetic);
    }

    #[test]
    fn hermetic_conflicts_with_an_explicit_backend() {
        assert!(Cli::try_parse_from(["mimux-server", "--hermetic", "--mux", "tmux"]).is_err());
    }
}
