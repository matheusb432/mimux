//! Command-line interface for serving the application and managing a detached server.
//!
//! Bare invocation remains serve mode because integration and browser tests pass serve flags
//! without a subcommand.

use std::net::IpAddr;

use clap::{Args, Parser, Subcommand, ValueEnum};
use mimux_models::{TerminalMultiplexer, TerminalShellLifecycle};
use qrcode::render::unicode::Dense1x2;

#[path = "../../cli_version.rs"]
mod cli_version;

pub(crate) fn terminal_qr_code(text: &str) -> qrcode::QrResult<String> {
    Ok(qrcode::QrCode::new(text)?
        .render::<Dense1x2>()
        .dark_color(Dense1x2::Light)
        .light_color(Dense1x2::Dark)
        .build())
}

/// Selects the terminal multiplexer adapter.
///
/// # Examples
///
/// ```
/// use mimux_models::TerminalMultiplexer;
/// use mimux_server::cli::MultiplexerKind;
///
/// assert_eq!(
///     TerminalMultiplexer::from(MultiplexerKind::Tmux),
///     TerminalMultiplexer::Tmux
/// );
/// ```
#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum MultiplexerKind {
    Tmux,
    HerdrCore,
}

impl From<MultiplexerKind> for TerminalMultiplexer {
    fn from(kind: MultiplexerKind) -> Self {
        match kind {
            MultiplexerKind::Tmux => Self::Tmux,
            MultiplexerKind::HerdrCore => Self::HerdrCore,
        }
    }
}

/// Parses serve flags or an operational subcommand.
#[derive(Parser, Debug)]
#[command(
    name = "mimux-server",
    version = cli_version::VERSION.as_str(),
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
    /// The one UDP address for WebTransport, such as `::` for every interface. Without it, the
    /// listener binds loopback, `server.proxy_stream_ip` if set, and this machine's Tailscale
    /// addresses while Tailscale Serve maps this server.
    #[arg(long)]
    pub webtransport_interface: Option<IpAddr>,
    /// UDP port for WebTransport. Defaults to the HTTP port; `--port 0` selects an ephemeral one.
    #[arg(long)]
    pub webtransport_port: Option<u16>,
    /// Multiplexer override. Without it, the persisted global terminal setting is used; `status`
    /// and `pick` fall back to tmux when that setting is unreadable or selects direct shells.
    #[arg(long, value_enum, global = true, conflicts_with = "hermetic")]
    pub mux: Option<MultiplexerKind>,
    /// Uses `.run/dev-state/` configuration and null multiplexer and project adapters.
    #[arg(long, global = true)]
    pub hermetic: bool,
    /// Serves the sample workspace `demo` prepared in the working directory: hermetic, but with
    /// direct shells for terminals and no push notifications, until standard input ends.
    #[arg(long, hide = true, conflicts_with_all = ["mux", "hermetic"])]
    pub demo: bool,
    /// Divides the waits between attempts at configured hosts, so tests can wait out a host's
    /// listings and retries in a fraction of their usual time.
    #[arg(long, hide = true, default_value = "1")]
    pub remote_host_timer_divisor: std::num::NonZeroU32,
    /// Reads this machine's networks from a file in place of the kernel's tables, one per line as
    /// `interface address broadcast-address gateway-mac`, so browser checks can stand in for the
    /// home network of a host they wake.
    #[arg(long, hide = true)]
    pub local_networks_file: Option<std::path::PathBuf>,
}

impl ServeArgs {
    /// What this serving process keeps away from.
    #[must_use]
    pub const fn isolation(&self) -> ServeIsolation {
        if self.demo {
            ServeIsolation::Demo
        } else if self.hermetic {
            ServeIsolation::Hermetic
        } else {
            ServeIsolation::Installed
        }
    }
}

/// What a serving process keeps away from.
///
/// # Examples
///
/// ```
/// use mimux_models::{TerminalMultiplexer, TerminalShellLifecycle};
/// use mimux_server::cli::ServeIsolation;
///
/// let tmux = TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::Tmux);
/// assert_eq!(
///     ServeIsolation::Hermetic.terminal_adapter_lifecycle(tmux),
///     None
/// );
/// assert_eq!(
///     ServeIsolation::Demo.terminal_adapter_lifecycle(tmux),
///     Some(TerminalShellLifecycle::Shell)
/// );
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServeIsolation {
    /// Nothing: the installed server uses this machine's state, services, and terminals.
    Installed,
    /// This machine's state and services, with no terminals, for development and tests.
    Hermetic,
    /// This machine's state and services, with direct shells for terminals and no push
    /// notifications, for `demo`, which holds the server's standard input until it stops.
    Demo,
}

impl ServeIsolation {
    /// Whether the server keeps its state under the working directory and uses null adapters in
    /// place of this machine's services.
    #[must_use]
    pub const fn is_hermetic(self) -> bool {
        !matches!(self, Self::Installed)
    }

    /// The lifecycle whose adapter runs terminals, given the `configured` one that the saved
    /// setting and `--mux` select; none without terminals.
    #[must_use]
    pub const fn terminal_adapter_lifecycle(
        self,
        configured: TerminalShellLifecycle,
    ) -> Option<TerminalShellLifecycle> {
        match self {
            Self::Installed => Some(configured),
            Self::Hermetic => None,
            Self::Demo => Some(TerminalShellLifecycle::Shell),
        }
    }

    /// Whether push notifications reach the subscriptions' push services.
    #[must_use]
    pub const fn sends_push(self) -> bool {
        !matches!(self, Self::Demo)
    }

    /// Whether the server stops once its standard input ends, as it does when the `demo` that
    /// started it ends, however that ends.
    #[must_use]
    pub const fn stops_when_input_ends(self) -> bool {
        matches!(self, Self::Demo)
    }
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
    /// Serves a disposable Mimux with sample data on loopback until interrupted, for trying it
    /// without a service, configuration, or pairing.
    Demo(crate::demo::DemoArgs),
    #[command(
        subcommand,
        about = "Runs a one-shot data snapshot operation for `mimux data`."
    )]
    Data(crate::data::DataCommand),
    /// Delivers this box's build to the other boxes for `mimux project deliver`.
    #[command(hide = true)]
    Deliver(crate::build_delivery::DeliverArgs),
    /// Exports the Android computer list for `mimux wake --qr` and the Android recipes.
    #[command(hide = true)]
    PhoneComputers(crate::phone_computer_list::PhoneComputersArgs),
    /// Manages the build of Mimux's Android app this box's server offers phones, for
    /// `just android update`.
    #[command(subcommand, hide = true)]
    AndroidApp(crate::android_app::AndroidAppCommand),
    /// Prints, as JSON for `mimux doctor`, the releases of the modules this build hosts and what
    /// its configuration readers refuse.
    #[command(hide = true)]
    Doctor,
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
    pub attach: Option<mimux_models::SessionName>,
    /// The port the server that starts this picker gives its new sessions as `MIMUX_PORT`.
    #[arg(long, hide = true)]
    pub terminal_instance_port: Option<mimux_models::connections::ConfiguredServerPort>,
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
    fn demo_runs_shells_without_push_until_its_input_ends_and_refuses_other_terminal_adapters() {
        let cli = Cli::try_parse_from(["mimux-server", "--demo", "--port", "0"]).unwrap();
        let isolation = cli.serve.isolation();
        let tmux = TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::Tmux);

        assert_eq!(isolation, ServeIsolation::Demo);
        assert!(isolation.is_hermetic());
        assert!(!isolation.sends_push());
        assert!(isolation.stops_when_input_ends());
        assert_eq!(
            isolation.terminal_adapter_lifecycle(tmux),
            Some(TerminalShellLifecycle::Shell)
        );
        for conflicting in [["--demo", "--hermetic"], ["--demo", "--mux=tmux"]] {
            assert!(Cli::try_parse_from(["mimux-server"].into_iter().chain(conflicting)).is_err());
        }
    }

    #[test]
    fn an_installed_server_runs_the_configured_terminals_sends_push_and_outlives_its_input() {
        let isolation = Cli::try_parse_from(["mimux-server"])
            .unwrap()
            .serve
            .isolation();
        let tmux = TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::Tmux);

        assert_eq!(isolation, ServeIsolation::Installed);
        assert!(!isolation.is_hermetic());
        assert!(isolation.sends_push());
        assert!(!isolation.stops_when_input_ends());
        assert_eq!(isolation.terminal_adapter_lifecycle(tmux), Some(tmux));
    }

    #[test]
    fn demo_parses_with_its_own_port() {
        let port = |arguments: &[&str]| match Cli::try_parse_from(arguments).unwrap().cmd {
            Some(Cmd::Demo(demo)) => Some(demo.port),
            _ => None,
        };

        assert_eq!(
            port(&["mimux-server", "demo"]),
            Some(crate::demo::DEMO_PORT_DEFAULT)
        );
        assert_eq!(port(&["mimux-server", "demo", "--port", "0"]), Some(0));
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
            Some(Cmd::Pick(PickArgs {
                attach: None,
                terminal_instance_port: None
            }))
        ));
    }

    #[test]
    fn pick_accepts_one_fixed_session() {
        let cli =
            Cli::try_parse_from(["mimux-server", "--mux", "tmux", "pick", "--attach", "work"])
                .unwrap();

        assert!(matches!(
            cli.cmd,
            Some(Cmd::Pick(PickArgs {
                attach: Some(ref name),
                terminal_instance_port: None
            })) if name.as_ref() == "work"
        ));
    }

    #[test]
    fn mux_accepts_supported_drivers_and_rejects_unknown_values() {
        let tmux = Cli::try_parse_from(["mimux-server", "--mux", "tmux"]).unwrap();
        assert_eq!(tmux.serve.mux, Some(MultiplexerKind::Tmux));

        let status =
            Cli::try_parse_from(["mimux-server", "status", "--mux", "herdr-core"]).unwrap();
        assert_eq!(status.serve.mux, Some(MultiplexerKind::HerdrCore));
        assert_eq!(
            TerminalMultiplexer::from(MultiplexerKind::HerdrCore).as_str(),
            "herdr-core"
        );

        for unknown in ["screen", "zellij"] {
            assert!(Cli::try_parse_from(["mimux-server", "--mux", unknown]).is_err());
        }
    }

    #[test]
    fn webtransport_interface_is_optional() {
        let routed = Cli::try_parse_from(["mimux-server"]).unwrap();
        assert_eq!(routed.serve.webtransport_interface, None);
        let fixed =
            Cli::try_parse_from(["mimux-server", "--webtransport-interface", "::"]).unwrap();
        assert_eq!(
            fixed.serve.webtransport_interface,
            Some(IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED))
        );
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
