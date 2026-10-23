use std::{ffi::OsString, num::NonZeroU16, path::PathBuf};

use clap::{Args, Parser, Subcommand};
use mimux_models::connections::ConfiguredServerPort;

/// Opens the native Mimux terminal for a local server, or raises the one already open.
#[derive(Debug, Parser)]
#[command(name = "mimux-gui", version)]
pub(crate) struct Invocation {
    /// Local server port. Defaults to `MIMUX_PORT`, then `server.port` in the Mimux
    /// configuration, then the server's default.
    #[arg(long, global = true)]
    pub port: Option<ConfiguredServerPort>,
    /// Profile to select, by name or id. A running window switches to it. The quake window has
    /// no profile of its own.
    #[arg(long)]
    pub profile: Option<String>,
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Reports whether the window for the port is running.
    Status,
    /// Closes the window for the port and waits until it exits.
    Stop,
    /// Opens the quake window for the port, a drop-down terminal with its own sessions that the
    /// `quake-terminal` GNOME extension places and toggles, or raises the one already open.
    Quake(QuakeArguments),
    /// Development only: runs a program on a local pseudo-terminal in a window that draws it as
    /// a session tab does, configured only by one Ghostty configuration file and without a
    /// server. The window closes when the program exits.
    #[command(hide = true)]
    DevTerminal(DevTerminalArguments),
}

#[derive(Debug, Args)]
pub(crate) struct QuakeArguments {
    #[command(subcommand)]
    pub command: Option<QuakeCommand>,
}

#[derive(Debug, Subcommand)]
pub(crate) enum QuakeCommand {
    /// Reports whether the quake window for the port is running.
    Status,
    /// Closes the quake window for the port and waits until it exits.
    Stop,
}

#[derive(Debug, Args)]
pub(crate) struct DevTerminalArguments {
    /// The only Ghostty configuration file the window reads.
    #[arg(long)]
    pub config: PathBuf,
    /// Columns of the grid the window opens with.
    #[arg(long, default_value = "80")]
    pub columns: NonZeroU16,
    /// Rows of the grid the window opens with.
    #[arg(long, default_value = "24")]
    pub rows: NonZeroU16,
    /// The program to run and its arguments, after `--`.
    #[arg(last = true, required = true)]
    pub command: Vec<OsString>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_port_applies_to_subcommands_and_profiles_only_to_launches() {
        for arguments in [
            ["mimux-gui", "stop", "--port", "7700"],
            ["mimux-gui", "--port", "7700", "stop"],
        ] {
            let invocation = Invocation::try_parse_from(arguments).unwrap();
            assert!(matches!(invocation.command, Some(Command::Stop)));
            assert_eq!(invocation.port.map(ConfiguredServerPort::get), Some(7700));
        }
        assert!(Invocation::try_parse_from(["mimux-gui", "stop", "--profile", "work"]).is_err());
        assert!(Invocation::try_parse_from(["mimux-gui", "--port", "0"]).is_err());
    }

    #[test]
    fn the_quake_launches_or_reports_or_stops_its_own_window() {
        for arguments in [
            &["mimux-gui", "--port", "7700", "quake"][..],
            &["mimux-gui", "quake", "--port", "7700"],
        ] {
            let invocation = Invocation::try_parse_from(arguments).unwrap();
            assert!(matches!(
                invocation.command,
                Some(Command::Quake(QuakeArguments { command: None }))
            ));
            assert_eq!(invocation.port.map(ConfiguredServerPort::get), Some(7700));
        }
        let stop = Invocation::try_parse_from(["mimux-gui", "quake", "stop"]).unwrap();
        assert!(matches!(
            stop.command,
            Some(Command::Quake(QuakeArguments {
                command: Some(QuakeCommand::Stop)
            }))
        ));
    }

    #[test]
    fn the_development_terminal_takes_a_configuration_a_grid_and_a_command_after_dashes() {
        let invocation = Invocation::try_parse_from([
            "mimux-gui",
            "dev-terminal",
            "--config",
            "appearance.conf",
            "--columns",
            "100",
            "--",
            "/bin/sh",
            "-c",
            "exit",
        ])
        .unwrap();
        let arguments = match invocation.command {
            Some(Command::DevTerminal(arguments)) => Some(arguments),
            _ => None,
        }
        .unwrap();
        assert_eq!(arguments.config, PathBuf::from("appearance.conf"));
        assert_eq!((arguments.columns.get(), arguments.rows.get()), (100, 24));
        assert_eq!(arguments.command, ["/bin/sh", "-c", "exit"]);
        for missing_command in [
            &["mimux-gui", "dev-terminal", "--config", "a.conf"][..],
            &["mimux-gui", "dev-terminal", "--config", "a.conf", "/bin/sh"],
        ] {
            assert!(Invocation::try_parse_from(missing_command).is_err());
        }
    }
}
