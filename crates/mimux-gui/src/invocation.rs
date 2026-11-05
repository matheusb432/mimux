use std::{ffi::OsString, num::NonZeroU16, path::PathBuf};

use clap::{Args, Parser, Subcommand, ValueEnum};
use mimux_models::{HostSession, RemoteHost, SessionName, connections::ConfiguredServerPort};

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
    /// Shows a session in the window for the port as the Agents panel's Open does: selects its
    /// tab, reattaches a stopped one, or opens it, adding its project to the profile. Raises the
    /// running window, or starts one that opens the session once it restored its tabs.
    Open(OpenArguments),
    /// Opens the quake window for the port, a drop-down terminal with its own sessions that the
    /// `quake-terminal` GNOME extension places and toggles, or raises the one already open.
    Quake(QuakeArguments),
    /// Development only: draws the Agents sidebar with invented agents, without a server, and
    /// writes it to a PNG file.
    #[command(hide = true)]
    DevAgents(DevAgentsArguments),
    /// Development only: runs a program on a local pseudo-terminal in a window that draws it as
    /// a session tab does, configured only by one Ghostty configuration file and without a
    /// server. The window closes when the program exits.
    #[command(hide = true)]
    DevTerminal(DevTerminalArguments),
}

#[derive(Debug, Args)]
pub(crate) struct DevAgentsArguments {
    /// Which invented agents to draw.
    #[arg(long, value_enum)]
    pub scene: DevAgentsScene,
    /// The sidebar's width in logical pixels.
    #[arg(long, default_value_t = 340)]
    pub width: i32,
    /// Where to write the picture.
    #[arg(long)]
    pub output: PathBuf,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum DevAgentsScene {
    /// Agents that need the owner, one row with its details open, and working and done agents.
    Triage,
    /// Nothing needs the owner.
    Calm,
    /// More agents than fit.
    Busy,
    /// No agents at all.
    Empty,
    /// The shelf closes and reopens, and a row's pin moves it twice before the row leaves, all
    /// after their timers fired.
    Reopen,
    /// A draw panics once, and the sidebar starts over.
    Restart,
    /// Every draw panics, and the sidebar stops at its limit.
    RestartLimit,
}

#[derive(Debug, Args)]
pub(crate) struct OpenArguments {
    /// The session's multiplexer name.
    pub session: SessionName,
    /// The configured host that runs the session; without it, this machine.
    #[arg(long)]
    pub host: Option<RemoteHost>,
}

impl OpenArguments {
    pub fn into_session(self) -> HostSession {
        match self.host {
            Some(host) => HostSession::remote(host, self.session),
            None => HostSession::local(self.session),
        }
    }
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
    fn open_names_a_session_on_this_machine_or_another_host() {
        let open = |arguments: &[&str]| match Invocation::try_parse_from(arguments)
            .map(|invocation| invocation.command)
        {
            Ok(Some(Command::Open(arguments))) => Some(arguments.into_session()),
            _ => None,
        };
        let alpha = SessionName::try_new("alpha".to_owned()).unwrap();
        assert_eq!(
            open(&["mimux-gui", "--port", "7700", "open", "alpha"]),
            Some(HostSession::local(alpha.clone()))
        );
        assert_eq!(
            open(&[
                "mimux-gui",
                "open",
                "alpha",
                "--host",
                "gus",
                "--port",
                "7700"
            ]),
            Some(HostSession::remote(
                RemoteHost::try_new("gus".to_owned()).unwrap(),
                alpha
            ))
        );
        assert_eq!(
            open(&["mimux-gui", "open", "--host", "gus", "--", "-dash"]),
            Some(HostSession::remote(
                RemoteHost::try_new("gus".to_owned()).unwrap(),
                SessionName::try_new("-dash".to_owned()).unwrap()
            ))
        );
        for invalid in [
            &["mimux-gui", "open"][..],
            &["mimux-gui", "open", "two words"],
            &["mimux-gui", "open", "alpha", "--host", "gus:22"],
            &["mimux-gui", "open", "alpha", "--profile", "work"],
        ] {
            assert!(
                Invocation::try_parse_from(invalid).is_err(),
                "{invalid:?} parsed"
            );
        }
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
