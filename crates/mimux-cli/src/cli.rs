use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};
use mimux_models::{
    MachineName, ProjectId,
    connections::{ConfiguredServerPort, PairedDeviceId, build_identity::BuildCommit},
};

#[path = "../../cli_version.rs"]
mod cli_version;

/// Reads an installed command's release, ignoring its optional build commit.
pub(crate) fn reported_release<'a>(program: &str, stdout: &'a str) -> Option<&'a str> {
    let (name, version) = stdout.trim().split_once(' ')?;
    if name != program && !(program == "gtl" && name == "git-tools") {
        return None;
    }
    let release = match version.split_once(" (") {
        Some((release, suffix)) => {
            BuildCommit::parse(suffix.strip_suffix(')')?).ok()?;
            release
        }
        None => version,
    };
    (!release.is_empty() && !release.contains(char::is_whitespace)).then_some(release)
}

/// Manages the local Mimux service and its workspace resources.
#[derive(Debug, Parser)]
#[command(
    name = "mimux",
    version = cli_version::VERSION.as_str(),
    about = "Install and manage Mimux",
    styles = clap_cargo::style::CLAP_STYLING
)]
pub struct Cli {
    /// Loopback port used by mimux-server. Defaults to `MIMUX_PORT`, config, then 7681; `demo`
    /// defaults to a port of its own.
    #[arg(long, global = true, value_parser = parse_port)]
    pub port: Option<ConfiguredServerPort>,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Try Mimux with sample projects; Ctrl-C deletes everything.
    ///
    /// The demo runs on loopback, apart from the installed Mimux. `--port` chooses its port, which
    /// defaults to the demo's own rather than `MIMUX_PORT` or the config.
    Demo,
    /// Choose how terminals run on first setup, name this machine and register the stopped service.
    Setup(SetupArgs),
    /// Start the registered Mimux user service.
    Up,
    /// Prepare Mimux, start it when needed, and open Connections.
    Connect(ConnectArgs),
    /// Print a 15-minute pairing code, link, and QR for another device.
    Pair(PairArgs),
    /// Report local mimux-server health.
    Status(StatusArgs),
    /// Check this machine's Mimux setup and say how to fix each step that fails.
    Doctor(crate::doctor::Arguments),
    /// Stop the registered Mimux user service.
    Down,
    /// Replace this release installation and restart its service.
    #[cfg(any(target_os = "linux", windows))]
    Update(crate::update::Arguments),
    /// Report, stream, and answer Claude Code and Codex agents.
    Agents(crate::agents::Arguments),
    /// List the local apps this computer's configuration names.
    Apps(crate::apps::Arguments),
    /// Serve the hooks of the Ask window's Claude Code conversations.
    #[command(hide = true)]
    Ask(crate::ask::Arguments),
    /// Open the settings picker that drives mimux-gui.
    #[cfg(target_os = "linux")]
    #[command(alias = "ghostty")]
    Gui(crate::gui::Arguments),
    /// Manage terminal sessions, actions, layouts, and controls.
    Terminal(crate::terminal::TerminalArgs),
    /// Install or print optional tmux bindings and open links Ctrl+clicked in tmux.
    #[cfg(unix)]
    Tmux(crate::tmux::Arguments),
    /// Record and report this machine's tmux, session, mimux, and system resource usage, and read
    /// what paired browsers reported about their connections.
    Monitor(crate::monitor::Arguments),
    /// Pair, list, or revoke device credentials.
    Devices(DeviceArgs),
    /// Manage projects and their terminal sessions.
    Project(ProjectArgs),
    /// Manage profiles, project membership, and saved terminal tabs.
    Profile(crate::profile::Arguments),
    /// Read and change persisted system settings.
    Settings(crate::settings::Arguments),
    /// Manage the server push key and push subscriptions.
    Push(crate::push::Arguments),
    /// Show what agents need on the phone's Lock Screen, on demand.
    PhoneCard(crate::phone_card::Arguments),
    /// Upload files through the server's ordinary upload API.
    File(crate::file::Arguments),
    /// Serve Mimux to a coding agent as a Model Context Protocol server on stdio.
    Mcp,
    /// Answer a request another machine's Mimux relays over SSH for this machine.
    #[command(hide = true)]
    Forward(crate::forward::Arguments),
    #[command(about = "Export or import portable Mimux data for cross-machine handoff.")]
    Data(DataArgs),
    /// Manage whether Mimux starts when the user logs in.
    Autostart(AutostartArgs),
    /// Manage the node-local Tailscale Serve mapping.
    Tailscale(TailscaleArgs),
    /// Stop and unregister the Mimux service, and remove Mimux's Tailscale Serve mapping and its
    /// agent hooks and MCP servers; `--purge` also deletes its configuration, data, logs, and
    /// caches.
    Uninstall(crate::uninstall::Arguments),
    /// Replicate the workspace with the other boxes.
    Workspace(crate::workspace::Arguments),
    /// Wake a configured host or show a QR code for Android setup.
    Wake(crate::wake::Arguments),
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
    Enable(TailscaleActionArgs),
    /// Inspect the Mimux HTTPS mapping.
    Status(StatusArgs),
    /// Disable only the Mimux root HTTPS handler.
    Disable(TailscaleActionArgs),
}

#[derive(Debug, Args)]
pub struct TailscaleActionArgs {
    /// Emit the resulting state as the versioned `tailscale status --json` report.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct SetupArgs {
    /// Skip questions and leave tmux configuration unchanged. On first setup, use tmux
    /// when available on Unix, otherwise plain shells. Leave the new Default profile empty.
    #[arg(long)]
    pub non_interactive: bool,
    /// Name this machine, as `remote.name` in the configuration. Without it, a configured name
    /// stays, and a missing one comes from this computer's host name while `remote.hosts` lists
    /// no other machine.
    #[arg(long, value_name = "NAME", value_parser = crate::machine_name::parse)]
    pub name: Option<MachineName>,
}

#[derive(Debug, Args)]
pub struct ConnectArgs {
    /// Print pairing and computer management links without opening a browser.
    #[arg(long)]
    pub no_open: bool,
    /// Name this machine as `mimux setup --name` does before starting Mimux. A running server
    /// keeps the name it started with, so another name is refused while it runs.
    #[arg(long, value_name = "NAME", value_parser = crate::machine_name::parse)]
    pub name: Option<MachineName>,
}

#[derive(Debug, Args)]
pub struct PairArgs {
    /// Restrict pairing to this route. Without an origin the default is Tailscale.
    #[arg(long, value_enum)]
    pub via: Option<PairRoute>,
    /// Pair at this configured origin. With --via, it must match that route.
    #[arg(long, value_parser = crate::connections::parse_origin)]
    pub origin: Option<mimux_models::connections::ConnectionOrigin>,
    /// Emit the pairing URL and expiry as JSON.
    #[arg(long)]
    pub json: bool,
    /// Lock the paired device behind a passcode read from standard input, without echo on a
    /// terminal.
    #[arg(long)]
    pub passcode_stdin: bool,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum PairRoute {
    Local,
    Tailscale,
}

#[derive(Debug, Args)]
pub struct DeviceArgs {
    #[command(subcommand)]
    pub command: DeviceCommand,
}

#[derive(Debug, Subcommand)]
pub enum DeviceCommand {
    /// Exchange a pairing code and return the device ID and session cookie as JSON.
    Pair(crate::connections::PairDeviceArguments),
    /// List browsers authorized to use this computer.
    List(StatusArgs),
    /// Revoke one browser and close its active connections.
    Revoke { device_id: String },
    /// Set or clear the passcode a paired device needs to unlock Mimux.
    Passcode {
        #[command(subcommand)]
        command: DevicePasscodeCommand,
    },
}

#[derive(Debug, Subcommand)]
pub enum DevicePasscodeCommand {
    /// Lock a device behind a passcode read from standard input, without echo on a terminal,
    /// and end its sessions.
    Set {
        #[arg(value_parser = parse_device_id)]
        device_id: PairedDeviceId,
    },
    /// Stop asking a device for a passcode, and end its sessions.
    Clear {
        #[arg(value_parser = parse_device_id)]
        device_id: PairedDeviceId,
    },
}

fn parse_device_id(value: &str) -> Result<PairedDeviceId, String> {
    PairedDeviceId::parse(value.to_owned()).map_err(|error| error.to_string())
}

#[derive(Debug, Args)]
pub struct ProjectArgs {
    #[command(subcommand)]
    pub command: ProjectCommand,
}

#[derive(Debug, Subcommand)]
pub enum ProjectCommand {
    /// Add one managed project from a JSON object.
    Add(Box<crate::project::add::Arguments>),
    /// Change selected project settings from a JSON object.
    Edit(Box<crate::project::edit::Arguments>),
    /// Delete a project, its profile memberships and saved tabs, and pwf's and gtl's settings for
    /// it, keeping its task files.
    Delete {
        #[arg(value_parser = parse_project_id)]
        project_id: ProjectId,
        #[arg(long)]
        json: bool,
    },
    /// Replace the project's icon, color override, and tab title policy.
    Appearance(crate::project::edit::AppearanceArguments),
    /// Create named terminal sessions for a managed project.
    Sessions {
        #[arg(value_parser = parse_project_id)]
        project_id: ProjectId,
        #[arg(required = true, num_args = 1.., value_parser = crate::terminal::parse_session_name)]
        session_names: Vec<mimux_models::SessionName>,
        #[arg(long)]
        json: bool,
    },
    /// Upload a file to the project's upload destination and print where it went.
    Upload(crate::file::ProjectUploadArguments),
    /// Clone the missing checkout of one managed project, or of every managed project, from its
    /// git remote; paused projects are included and existing directories are left alone.
    Clone(crate::project::clone::Arguments),
    /// Archive a managed project's working tree as tar+zstd, honoring its ignore files, or every
    /// active project that includes itself in full exports into one tar.
    Export(Box<crate::project::export::Arguments>),
    /// Deliver this box's build of the checkout holding the current directory to the other boxes
    /// `remote.hosts` lists, unless the project's build delivery is off.
    Deliver(Box<crate::project::deliver::Arguments>),
    /// List all projects, including paused and unmanaged projects, in project-ID order.
    List {
        /// Emit complete project records as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Print `directory<TAB>ID<TAB>display name` for each active project, in ID order.
    #[command(name = "ls")]
    Ls {
        /// List a profile's active projects in the profile's order: this box's active profile, or
        /// the named profile.
        #[arg(long, value_name = "NAME", num_args = 0..=1, default_missing_value = "")]
        profile: Option<String>,
    },
    /// Get one complete project record as JSON, or one of its values.
    Get {
        /// Project ID.
        #[arg(value_parser = parse_project_id)]
        project_id: ProjectId,
        /// Print only this value.
        #[arg(long, value_enum)]
        field: Option<crate::project::ProjectField>,
    },
    /// Pause one project, or every managed project of a kind, and hide them from profiles, Files,
    /// and Terminal.
    Pause(crate::project::SelectionArguments),
    /// Resume one project, or the projects of a kind that a pause by kind paused, and restore
    /// their retained profile memberships; projects paused by ID stay paused until resumed by ID.
    Resume(crate::project::SelectionArguments),
    /// Take a project out of management, hiding it wherever a paused project is hidden.
    Unmanage {
        #[arg(value_parser = parse_project_id)]
        project_id: ProjectId,
        /// Emit the result as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Bring an unmanaged project back under management.
    Manage {
        #[arg(value_parser = parse_project_id)]
        project_id: ProjectId,
        /// Emit the result as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Replace a project's groups; no groups clears them.
    Groups {
        #[arg(value_parser = parse_project_id)]
        project_id: ProjectId,
        #[arg(value_name = "GROUP")]
        groups: Vec<String>,
        /// Emit the result as JSON.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Args)]
pub struct DataArgs {
    #[command(subcommand)]
    pub command: DataCommand,
}

#[derive(Debug, Subcommand)]
pub enum DataCommand {
    #[command(
        about = "Write a consistent snapshot of the Mimux database and portable configuration."
    )]
    Export {
        #[arg(
            long,
            value_name = "DIR",
            help = "Snapshot directory to create; its parent must exist."
        )]
        to: PathBuf,
    },
    #[command(
        about = "Replace the Mimux database with a snapshot, forward-migrating an older one."
    )]
    Import {
        #[arg(
            long,
            value_name = "DIR",
            help = "Snapshot directory written by `mimux data export`."
        )]
        from: PathBuf,
        #[arg(
            long,
            help = "Import while this machine shares its workspace with another, replacing the \
                    workspace there too."
        )]
        force: bool,
    },
}

pub(crate) fn parse_project_id(value: &str) -> Result<ProjectId, String> {
    ProjectId::try_new(value.to_owned())
        .map_err(|_| "project ID must contain 2–4 ASCII letters".to_owned())
}

fn parse_port(value: &str) -> Result<ConfiguredServerPort, String> {
    value
        .parse()
        .map_err(|error: mimux_models::connections::ConfiguredServerPortError| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_checks_require_the_named_program_and_a_single_version_line() {
        assert_eq!(
            reported_release("mimux-server", "mimux-server 1.2.3 (abcd)\n"),
            Some("1.2.3")
        );
        for output in [
            "mimux 1.2.3",
            "mimux-server 1.2.3 extra",
            "mimux-server 1.2.3 (abcd)\nmore",
            "mimux-server 1.2.3 ()",
            "mimux-server 1.2.3 (abc)",
            "mimux-server 1.2.3 (ABCD)",
        ] {
            assert_eq!(reported_release("mimux-server", output), None);
        }
    }

    #[test]
    fn an_explicit_origin_does_not_imply_a_tailscale_requirement() {
        let cli = Cli::try_parse_from(["mimux", "pair", "--origin", "https://desk.example.test"])
            .unwrap();
        assert!(matches!(
            cli.command,
            Command::Pair(PairArgs {
                via: None,
                origin: Some(_),
                ..
            })
        ));
    }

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
        assert_eq!(
            before.port,
            Some(ConfiguredServerPort::try_new(9000).unwrap())
        );
        assert_eq!(
            after.port,
            Some(ConfiguredServerPort::try_new(9000).unwrap())
        );
    }

    #[test]
    fn rejects_port_zero() {
        assert!(Cli::try_parse_from(["mimux", "--port", "0", "status"]).is_err());
    }

    #[test]
    fn domain_ids_and_revisions_reject_zero_and_integer_overflow() {
        for prefix in [
            ["mimux", "profile", "get"].as_slice(),
            &["mimux", "terminal", "action", "get"],
            &["mimux", "terminal", "menu", "get"],
            &["mimux", "terminal", "keybar", "get"],
            &["mimux", "terminal", "layout", "get"],
            &["mimux", "terminal", "controls", "get"],
        ] {
            assert!(Cli::try_parse_from(prefix.iter().copied().chain(["1"])).is_ok());
            for value in ["0", "9223372036854775808"] {
                assert!(Cli::try_parse_from(prefix.iter().copied().chain([value])).is_err());
            }
        }
        for (revision, valid) in [("1", true), ("0", false), ("9223372036854775808", false)] {
            assert_eq!(
                Cli::try_parse_from([
                    "mimux",
                    "terminal",
                    "controls",
                    "delete",
                    "1",
                    "--expected-revision",
                    revision,
                ])
                .is_ok(),
                valid,
            );
        }
    }

    #[test]
    fn uninstall_takes_no_home_alias_which_would_read_as_the_users_home() {
        assert!(Cli::try_parse_from(["mimux", "uninstall", "--home", "elsewhere"]).is_err());
        assert!(
            Cli::try_parse_from(["mimux", "agents", "uninstall", "--home", "elsewhere"]).is_ok()
        );
    }

    #[test]
    fn uninstall_takes_yes_only_with_purge() {
        assert!(Cli::try_parse_from(["mimux", "uninstall"]).is_ok());
        assert!(Cli::try_parse_from(["mimux", "uninstall", "--purge", "--yes"]).is_ok());
        assert!(Cli::try_parse_from(["mimux", "uninstall", "--yes"]).is_err());
    }

    #[test]
    fn parses_setup_lifecycle_and_autostart_commands() {
        assert!(matches!(
            Cli::try_parse_from(["mimux", "setup"]).unwrap().command,
            Command::Setup(SetupArgs {
                name: None,
                non_interactive: false
            })
        ));
        assert!(Cli::try_parse_from(["mimux", "setup", "--name", "my desk"]).is_err());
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
