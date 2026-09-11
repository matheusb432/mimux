use clap::{Args, Parser, Subcommand};

/// Installs and manages the local Mimux service and private tailnet access.
#[derive(Debug, Parser)]
#[command(name = "mimux", version, about = "Install and manage Mimux")]
pub struct Cli {
    /// Loopback port used by mimux-server. Defaults to `MIMUX_PORT`, config, then 7681.
    #[arg(long, global = true, value_parser = parse_port)]
    pub port: Option<u16>,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Prepare Mimux, start it when needed, and open Connections.
    Connect(ConnectArgs),
    /// Manage local network access without restarting terminals.
    Lan(LanArgs),
    /// Print a 15-minute pairing code, link, and QR for another device.
    Pair(PairArgs),
    /// List or revoke paired browsers.
    Devices(DeviceArgs),
    /// Validate prerequisites and register the stopped user service.
    Setup,
    /// Start the registered Mimux user service.
    Up,
    /// Stop the registered Mimux user service.
    Down,
    /// Report local mimux-server health.
    Status(StatusArgs),
    /// Manage whether Mimux starts when the user logs in.
    Autostart(AutostartArgs),
    /// Manage the node-local Tailscale Serve mapping.
    Tailscale(TailscaleArgs),
}

#[derive(Debug, Args)]
pub struct AutostartArgs {
    #[command(subcommand)]
    pub command: AutostartCommand,
}

#[derive(Debug, Subcommand)]
pub enum AutostartCommand {
    /// Start Mimux automatically when the user logs in.
    Enable,
    /// Keep Mimux stopped until `mimux up` is run.
    Disable,
}

#[derive(Debug, Args)]
pub struct StatusArgs {
    /// Emit a versioned JSON status report.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct TailscaleArgs {
    #[command(subcommand)]
    pub command: TailscaleCommand,
}

#[derive(Debug, Subcommand)]
pub enum TailscaleCommand {
    /// Enable the Mimux HTTPS mapping without starting mimux-server.
    Enable,
    /// Inspect the Mimux HTTPS mapping.
    Status(StatusArgs),
    /// Disable only the Mimux root HTTPS handler.
    Disable,
}

#[derive(Debug, Args)]
pub struct ConnectArgs {
    /// Print pairing and computer management links without opening a browser.
    #[arg(long)]
    pub no_open: bool,
}

#[derive(Debug, Args)]
pub struct LanArgs {
    #[command(subcommand)]
    pub command: LanCommand,
}

#[derive(Debug, Subcommand)]
pub enum LanCommand {
    /// Enable unencrypted access from private IPv4 networks.
    Enable {
        /// LAN listener port. Reuses the saved port or selects one on first use.
        #[arg(long, value_parser = parse_port)]
        listen_port: Option<u16>,
    },
    /// Report LAN listener and IP addresses.
    Status(StatusArgs),
    /// Stop LAN access and detach its clients, preserving named shells.
    Disable,
}

#[derive(Debug, Args)]
pub struct PairArgs {
    /// Choose the enabled connection to pair through.
    #[arg(long, value_enum, default_value = "lan")]
    pub via: PairRoute,
    /// Select a reported address, such as an IP fallback.
    #[arg(long)]
    pub origin: Option<String>,
    /// Emit the pairing URL and expiry as JSON.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum PairRoute {
    Lan,
    Tailscale,
}

#[derive(Debug, Args)]
pub struct DeviceArgs {
    #[command(subcommand)]
    pub command: DeviceCommand,
}

#[derive(Debug, Subcommand)]
pub enum DeviceCommand {
    /// List browsers authorized to use this computer.
    List(StatusArgs),
    /// Revoke one browser and close its active connections.
    Revoke { device_id: String },
}

fn parse_port(value: &str) -> Result<u16, String> {
    let port = value
        .parse::<u16>()
        .map_err(|_| "port must be an integer from 1 through 65535".to_owned())?;
    if port == 0 {
        return Err("port must be an integer from 1 through 65535".to_owned());
    }
    Ok(port)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_server_and_tailscale_status_json() {
        let server = Cli::try_parse_from(["mimux", "status", "--json"]).unwrap();
        assert!(matches!(
            server.command,
            Command::Status(StatusArgs { json: true })
        ));

        let tailscale = Cli::try_parse_from(["mimux", "tailscale", "status", "--json"]).unwrap();
        assert!(matches!(
            tailscale.command,
            Command::Tailscale(TailscaleArgs {
                command: TailscaleCommand::Status(StatusArgs { json: true })
            })
        ));
    }

    #[test]
    fn global_port_is_accepted_before_or_after_subcommands() {
        let before = Cli::try_parse_from(["mimux", "--port", "9000", "status"]).unwrap();
        let after =
            Cli::try_parse_from(["mimux", "tailscale", "status", "--port", "9000"]).unwrap();
        assert_eq!(before.port, Some(9000));
        assert_eq!(after.port, Some(9000));
    }

    #[test]
    fn rejects_port_zero() {
        assert!(Cli::try_parse_from(["mimux", "--port", "0", "status"]).is_err());
    }

    #[test]
    fn parses_setup_lifecycle_and_autostart_commands() {
        assert!(matches!(
            Cli::try_parse_from(["mimux", "setup"]).unwrap().command,
            Command::Setup
        ));
        assert!(matches!(
            Cli::try_parse_from(["mimux", "up"]).unwrap().command,
            Command::Up
        ));
        assert!(matches!(
            Cli::try_parse_from(["mimux", "down"]).unwrap().command,
            Command::Down
        ));
        assert!(matches!(
            Cli::try_parse_from(["mimux", "autostart", "enable"])
                .unwrap()
                .command,
            Command::Autostart(AutostartArgs {
                command: AutostartCommand::Enable
            })
        ));
        assert!(matches!(
            Cli::try_parse_from(["mimux", "autostart", "disable"])
                .unwrap()
                .command,
            Command::Autostart(AutostartArgs {
                command: AutostartCommand::Disable
            })
        ));
    }
}
