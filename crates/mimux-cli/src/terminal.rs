use clap::{Args, Subcommand};
use mimux_models::{SessionName, connections::ConfiguredServerPort};

use crate::{error::Error, output::Outcome};

mod action;
mod activity;
mod controls;
mod keybar;
mod layout;
mod menu;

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
    Activity(activity::Arguments),
    /// List live session names.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Check whether a named session is live, returning JSON.
    Check {
        #[arg(value_parser = parse_session_name)]
        session: SessionName,
    },
    /// Start a session outside every project in the home directory, named BASE or the first
    /// free BASE-<n>, and print its name.
    Scratch {
        #[arg(value_parser = parse_session_name)]
        base: SessionName,
    },
    /// Terminate a session process; use profile tabs close to close only saved tabs.
    Delete {
        #[arg(value_parser = parse_session_name)]
        session: SessionName,
        #[arg(long)]
        json: bool,
    },
    /// Attach to an existing session; Ctrl+] detaches without closing its saved tab.
    Attach {
        #[arg(value_parser = parse_session_name)]
        session: SessionName,
    },
}

pub(crate) fn parse_session_name(value: &str) -> Result<SessionName, String> {
    SessionName::try_new(value.to_owned()).map_err(|error| error.to_string())
}

/// Starts a session outside every project on this machine and prints the name it took, which a
/// remote server reads through `ssh` from the last line.
async fn start_scratch(port: ConfiguredServerPort, base: SessionName) -> Result<Outcome, Error> {
    use mimux_client::request;
    use mimux_wire::pb;

    use crate::{output::ExitCode, rpc};

    let client = rpc::connect(port).await?;
    let session_name = client
        .terminal_sessions()
        .start_scratch_terminal_session(request(pb::StartScratchTerminalSessionRequest {
            name_base: base.into_inner(),
            host: None,
        }))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner()
        .session_name;
    Ok(Outcome {
        code: ExitCode::Success,
        stdout: format!("{session_name}\n"),
        stderr: String::new(),
    })
}

pub(crate) async fn run(
    port: ConfiguredServerPort,
    arguments: TerminalArgs,
) -> Result<Outcome, Error> {
    use mimux_client::request;
    use mimux_wire::pb;

    use crate::{output::ExitCode, rpc};

    match arguments.command {
        TerminalCommand::Action(arguments) => action::run(port, arguments).await,
        TerminalCommand::Layout(arguments) => layout::run(port, arguments).await,
        TerminalCommand::Keybar(arguments) => keybar::run(port, arguments).await,
        TerminalCommand::Menu(arguments) => menu::run(port, arguments).await,
        TerminalCommand::Controls(arguments) => controls::run(port, arguments).await,
        TerminalCommand::Activity(arguments) => activity::run(port, arguments).await,
        TerminalCommand::List { json } => {
            let client = crate::rpc::connect(port).await?;
            let sessions = client
                .terminal_sessions()
                .list_terminal_sessions(request(pb::ListTerminalSessionsRequest {}))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner()
                .session_names;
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
        TerminalCommand::Check { session } => {
            let client = crate::rpc::connect(port).await?;
            let live = client
                .terminal_sessions()
                .check_terminal_session(request(pb::CheckTerminalSessionRequest {
                    session_name: session.to_string(),
                    host: None,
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
        TerminalCommand::Scratch { base } => Box::pin(start_scratch(port, base)).await,
        TerminalCommand::Delete { session, json } => {
            let client = crate::rpc::connect(port).await?;
            client
                .terminal_sessions()
                .delete_terminal_session(request(pb::DeleteTerminalSessionRequest {
                    host: None,
                    session_name: session.to_string(),
                }))
                .await
                .map_err(|status| rpc::error(&status))?;
            Outcome::mutation("Deleted terminal session", session.to_string(), json)
        }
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
