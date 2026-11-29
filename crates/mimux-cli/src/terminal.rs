use clap::{Args, Subcommand};
use mimux_models::{
    ProjectPath, RemoteHost, ScratchSessionBase, SessionName, connections::ConfiguredServerPort,
};

use crate::{error::Error, output::Outcome};

mod action;
mod activity;
mod controls;
mod keybar;
mod layout;
mod menu;
mod panes;
mod relay;

#[cfg(target_os = "linux")]
mod attach;
#[cfg(target_os = "linux")]
mod tty;

#[derive(Debug, Args)]
pub(crate) struct TerminalArgs {
    #[command(subcommand)]
    command: TerminalCommand,
}

#[derive(Debug, Subcommand)]
enum TerminalCommand {
    /// Manage reusable terminal actions and their placements.
    Action(action::Arguments),
    /// Manage terminal layouts and the user default.
    Layout(layout::Arguments),
    /// Manage ordered terminal keybars.
    Keybar(keybar::Arguments),
    /// Manage command palette menu graphs.
    Menu(menu::Arguments),
    /// Manage terminal control arrangements and opacity.
    Controls(controls::Arguments),
    /// Follow this machine's terminal activity for another host's Mimux.
    #[command(hide = true)]
    Activity(activity::Arguments),
    /// List live session names.
    List {
        /// A configured `[remote] hosts` alias, whose latest listing names its sessions.
        #[arg(long, value_parser = parse_remote_host)]
        host: Option<RemoteHost>,
        #[arg(long)]
        json: bool,
    },
    /// Check whether a named session is live, returning JSON.
    Check {
        #[arg(value_parser = parse_session_name)]
        session: SessionName,
        /// A configured `[remote] hosts` alias, answered from its latest listing.
        #[arg(long, value_parser = parse_remote_host)]
        host: Option<RemoteHost>,
    },
    /// Start a session outside every project, named BASE or the first free BASE-<n>, and print
    /// its name; a command after `--` is typed into its shell once the shell answers.
    Scratch {
        #[arg(value_parser = parse_scratch_base)]
        base: ScratchSessionBase,
        /// An existing absolute directory on the session's machine; defaults to the home
        /// directory there.
        #[arg(long = "dir", value_parser = parse_directory)]
        directory: Option<ProjectPath>,
        /// A configured `[remote] hosts` alias whose own Mimux starts the session there.
        #[arg(long, value_parser = parse_remote_host)]
        host: Option<RemoteHost>,
        /// The command line after `--`: its words, joined with spaces, are typed into the shell
        /// as written, so the shell expands and splits them again.
        #[arg(last = true, num_args = 1.., value_name = "COMMAND")]
        command: Vec<String>,
    },
    /// Terminate a session process; use profile tabs close to close only saved tabs.
    Delete {
        #[arg(value_parser = parse_session_name)]
        session: SessionName,
        /// A configured `[remote] hosts` alias whose own Mimux ends the session there.
        #[arg(long, value_parser = parse_remote_host)]
        host: Option<RemoteHost>,
        #[arg(long)]
        json: bool,
    },
    /// List every pane of the tmux sessions with its foreground command, directory, and title.
    Panes(panes::PanesArguments),
    /// Print the plain text a session's pane shows, or its last lines of history and screen.
    Capture(panes::CaptureArguments),
    /// Type text, then named keys, then Enter into a session's pane, whatever it runs.
    Send(panes::SendArguments),
    /// Type a command line and Enter into a shell: a new project or scratch session's, or the
    /// pane a running session shows when it runs a shell.
    Run(panes::RunArguments),
    /// Show one of this machine's sessions to another host's Mimux. Standard input carries a
    /// terminal hello, then client frames; standard output carries the server's frames. Each is
    /// length-prefixed.
    #[command(hide = true)]
    Relay,
    /// Attach to an existing session; Ctrl+] detaches without closing its saved tab.
    Attach {
        #[arg(value_parser = parse_session_name)]
        session: SessionName,
    },
}

pub(crate) fn parse_session_name(value: &str) -> Result<SessionName, String> {
    SessionName::try_new(value.to_owned()).map_err(|error| error.to_string())
}

fn parse_scratch_base(value: &str) -> Result<ScratchSessionBase, String> {
    let base = parse_session_name(value)?;
    ScratchSessionBase::try_new(base).map_err(|error| error.to_string())
}

pub(crate) fn parse_remote_host(value: &str) -> Result<RemoteHost, String> {
    RemoteHost::try_new(value.to_owned()).map_err(|error| error.to_string())
}

fn parse_directory(value: &str) -> Result<ProjectPath, String> {
    ProjectPath::try_new(value.into()).map_err(|_| "the directory must be absolute".to_owned())
}

/// Starts a session outside every project on this machine or `host`, in `directory` there or
/// else the home directory there, types `command` into its shell when one is given, and prints
/// the name it took, which a remote server reads through `ssh` from the last line.
async fn start_scratch(
    port: ConfiguredServerPort,
    base: ScratchSessionBase,
    directory: Option<ProjectPath>,
    host: Option<RemoteHost>,
    command: Vec<String>,
) -> Result<Outcome, Error> {
    use mimux_client::host_request;
    use mimux_models::terminal::TerminalCommandLine;
    use mimux_wire::pb::{self, run_terminal_command_request::Target};

    use crate::{output::ExitCode, rpc};

    let command = (!command.is_empty())
        .then(|| TerminalCommandLine::try_new(command.join(" ")))
        .transpose()
        .map_err(|error| Error::InvalidInvocation(error.to_string()))?;
    let directory = directory.map(|directory| directory.to_string());
    let client = rpc::connect(port).await?;
    let session_name = match command {
        None => {
            client
                .terminal_sessions()
                .start_scratch_terminal_session(host_request(
                    pb::StartScratchTerminalSessionRequest {
                        name_base: base.as_session_name().to_string(),
                        host: host.as_ref().map(ToString::to_string),
                        directory,
                    },
                ))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner()
                .session_name
        }
        Some(command) => {
            client
                .terminal_sessions()
                .run_terminal_command(host_request(pb::RunTerminalCommandRequest {
                    host: host.as_ref().map(ToString::to_string),
                    target: Some(Target::ScratchNameBase(base.as_session_name().to_string())),
                    directory,
                    command: command.as_ref().to_owned(),
                    busy_allowed: false,
                    posix_shell_required: false,
                    idle_session_name: None,
                }))
                .await
                .map_err(|status| panes::run_error(&status, host.as_ref()))?
                .into_inner()
                .session_name
        }
    };
    Ok(Outcome {
        code: ExitCode::Success,
        stdout: format!("{session_name}\n"),
        stderr: String::new(),
    })
}

/// Lists this machine's sessions, or the sessions `host`'s latest listing names.
async fn list(
    port: ConfiguredServerPort,
    host: Option<RemoteHost>,
    json: bool,
) -> Result<Outcome, Error> {
    use mimux_client::request;
    use mimux_wire::pb::{self, remote_host_sessions::Listing};

    use crate::{output::ExitCode, rpc};

    let client = rpc::connect(port).await?;
    let listing = client
        .terminal_sessions()
        .list_terminal_sessions(request(pb::ListTerminalSessionsRequest {}))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner();
    let sessions = match host {
        None => listing.session_names,
        Some(host) => {
            let remote = listing
                .remote_hosts
                .into_iter()
                .find(|remote| remote.host == host.as_ref())
                .ok_or_else(|| {
                    Error::InvalidInvocation(format!("{host} is not a configured remote host"))
                })?;
            let unavailable = mimux_models::RemoteHostSessions::try_from(remote.clone())
                .ok()
                .and_then(|remote| remote.unavailable());
            match remote.listing {
                Some(Listing::Running(running)) => running.session_names,
                Some(Listing::Unreachable(reason)) => {
                    let state = unavailable_state(&host, unavailable.as_ref());
                    return Err(Error::Unavailable(format!("{state}: {reason}")));
                }
                None => {
                    return Err(Error::Unavailable(format!(
                        "{host} has not been listed yet; try again shortly"
                    )));
                }
            }
        }
    };
    if json {
        Outcome::json(ExitCode::Success, &sessions)
    } else {
        Ok(Outcome {
            code: ExitCode::Success,
            stdout: if sessions.is_empty() {
                String::new()
            } else {
                format!("{}\n", sessions.join("\n"))
            },
            stderr: String::new(),
        })
    }
}

pub(crate) async fn run(
    port: ConfiguredServerPort,
    arguments: TerminalArgs,
) -> Result<Outcome, Error> {
    use mimux_client::{host_request, request};
    use mimux_wire::pb;

    use crate::{output::ExitCode, rpc};

    match arguments.command {
        TerminalCommand::Action(arguments) => action::run(port, arguments).await,
        TerminalCommand::Layout(arguments) => layout::run(port, arguments).await,
        TerminalCommand::Keybar(arguments) => keybar::run(port, arguments).await,
        TerminalCommand::Menu(arguments) => menu::run(port, arguments).await,
        TerminalCommand::Controls(arguments) => controls::run(port, arguments).await,
        TerminalCommand::Activity(arguments) => activity::run(port, arguments).await,
        TerminalCommand::Relay => Box::pin(relay::run(port)).await,
        TerminalCommand::List { host, json } => Box::pin(list(port, host, json)).await,
        TerminalCommand::Check { session, host } => {
            let client = crate::rpc::connect(port).await?;
            let live = client
                .terminal_sessions()
                .check_terminal_session(request(pb::CheckTerminalSessionRequest {
                    session_name: session.to_string(),
                    host: host.as_ref().map(ToString::to_string),
                }))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner()
                .live;
            Outcome::json(
                ExitCode::Success,
                &serde_json::json!({"session_name": session.to_string(), "live": live}),
            )
        }
        TerminalCommand::Scratch {
            base,
            directory,
            host,
            command,
        } => Box::pin(start_scratch(port, base, directory, host, command)).await,
        TerminalCommand::Delete {
            session,
            host,
            json,
        } => {
            let client = crate::rpc::connect(port).await?;
            client
                .terminal_sessions()
                .delete_terminal_session(host_request(pb::DeleteTerminalSessionRequest {
                    host: host.as_ref().map(ToString::to_string),
                    session_name: session.to_string(),
                }))
                .await
                .map_err(|status| rpc::error(&status))?;
            Outcome::mutation("Deleted terminal session", session.to_string(), json)
        }
        TerminalCommand::Panes(arguments) => Box::pin(panes::panes(port, arguments)).await,
        TerminalCommand::Capture(arguments) => Box::pin(panes::capture(port, arguments)).await,
        TerminalCommand::Send(arguments) => Box::pin(panes::send(port, arguments)).await,
        TerminalCommand::Run(arguments) => Box::pin(panes::run(port, arguments)).await,
        TerminalCommand::Attach { session } => {
            #[cfg(target_os = "linux")]
            {
                attach::run(port, session).await
            }
            #[cfg(not(target_os = "linux"))]
            {
                let _ = (port, session);
                Err(Error::Unavailable(
                    "native terminal attachment currently requires Linux".into(),
                ))
            }
        }
    }
}

/// Why `host` does not answer, as `unavailable` says when the serving box classified it.
pub(crate) fn unavailable_state(
    host: &mimux_models::RemoteHost,
    unavailable: Option<&mimux_models::RemoteHostUnavailable>,
) -> String {
    let Some(unavailable) = unavailable else {
        return format!("{host} is not answering");
    };
    let since = unavailable
        .since()
        .and_then(|since| jiff::Timestamp::from_millisecond(since.unix_millis()).ok());
    host_state(host, unavailable.cause(), since)
}

/// Why `host` does not answer, as far as the serving box can tell, such as `tower has been asleep
/// or off since 2026-11-27T23:22:00Z`.
pub(crate) fn host_state(
    host: &mimux_models::RemoteHost,
    cause: mimux_models::RemoteHostUnavailableCause,
    since: Option<jiff::Timestamp>,
) -> String {
    use mimux_models::RemoteHostUnavailableCause;
    match (cause, since) {
        (RemoteHostUnavailableCause::NotAnswering, _) => format!("{host} is not answering"),
        (RemoteHostUnavailableCause::AsleepOrOff, Some(since)) => {
            format!("{host} has been asleep or off since {since}")
        }
        (RemoteHostUnavailableCause::AsleepOrOff, None) => format!("{host} is asleep or off"),
        (RemoteHostUnavailableCause::MimuxNotAnswering, _) => {
            format!("{host} is on, but its Mimux is not answering")
        }
        (RemoteHostUnavailableCause::NetworkUnreachable, _) => {
            format!("{host} cannot be reached over the network")
        }
        (RemoteHostUnavailableCause::WentToSleep { reason }, since) => {
            let since = since.map_or_default(|since| format!(" at {since}"));
            match reason {
                mimux_models::RemoteHostSleepReason::Idle => {
                    format!("{host} went to sleep{since} (idle)")
                }
                mimux_models::RemoteHostSleepReason::LidClosed => {
                    format!("{host} went to sleep{since} (lid closed)")
                }
                mimux_models::RemoteHostSleepReason::Requested
                | mimux_models::RemoteHostSleepReason::Unknown => {
                    format!("{host} went to sleep{since}")
                }
            }
        }
        (
            RemoteHostUnavailableCause::ShutDown {
                kind: mimux_models::RemoteHostShutdownKind::Reboot,
            },
            Some(since),
        ) => format!("{host} began restarting at {since}"),
        (
            RemoteHostUnavailableCause::ShutDown {
                kind: mimux_models::RemoteHostShutdownKind::Reboot,
            },
            None,
        ) => format!("{host} began restarting"),
        (RemoteHostUnavailableCause::ShutDown { .. }, since) => {
            let since = since.map_or_default(|since| format!(" at {since}"));
            format!("{host} shut down{since}")
        }
    }
}
