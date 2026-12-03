//! `mimux terminal panes|capture|send|run`: the panes of this machine's or a host's tmux or
//! herdr-core sessions, which agents and scripts read, type into, and run commands in.

use std::{
    io::Read as _,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use clap::Args;
use mimux_client::host_request;
use mimux_models::{
    ProjectId, ProjectPath, RemoteHost, ScratchSessionBase, SessionName,
    connections::ConfiguredServerPort,
    terminal::{
        TerminalCaptureLineCount, TerminalCommandLine, TerminalInputKey, TerminalInputText,
        TerminalPaneInput,
    },
    terminal_activity::TerminalPaneId,
};
use mimux_wire::{
    pb::{self, run_terminal_command_request},
    terminal::pane_listing,
};
use serde::Serialize;
use tokio::{
    io::{AsyncWrite, AsyncWriteExt as _},
    sync::mpsc,
};

use super::{parse_directory, parse_remote_host, parse_scratch_base, parse_session_name};
use crate::{
    cli::parse_project_id,
    error::Error,
    output::{ExitCode, Outcome},
    rpc,
};

/// Bounds the listing requests read ahead of their listings.
const LISTING_REQUESTS_QUEUE_MAX: usize = 4;

#[derive(Debug, Args)]
pub(super) struct PanesArguments {
    /// A configured `[remote] hosts` alias whose own Mimux lists its panes.
    #[arg(long, value_parser = parse_remote_host)]
    host: Option<RemoteHost>,
    /// Print each session and its panes as JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
pub(super) struct CaptureArguments {
    #[arg(value_parser = parse_session_name)]
    session: SessionName,
    /// A pane of the session, such as `%3`, or a herdr-core terminal such as `t3`; defaults to
    /// the pane the session shows.
    #[arg(long, value_parser = parse_pane)]
    pane: Option<TerminalPaneId>,
    /// Print the last N lines of the pane's history and screen instead of its screen.
    #[arg(long, value_parser = parse_line_count)]
    lines: Option<TerminalCaptureLineCount>,
    /// A configured `[remote] hosts` alias that runs the session.
    #[arg(long, value_parser = parse_remote_host)]
    host: Option<RemoteHost>,
    /// Print the pane, the text, and whether the server's bound dropped earlier lines as JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
pub(super) struct SendArguments {
    #[arg(value_parser = parse_session_name)]
    session: SessionName,
    /// Text typed literally before any keys; besides tab and newline, control keys go in `--key`.
    #[arg(value_parser = parse_input_text)]
    text: Option<TerminalInputText>,
    /// A tmux key name typed after the text, in order: `Enter`, `Escape`, `Tab`, `BTab`,
    /// `BSpace`, `Up`, `Down`, `Left`, `Right`, `Home`, `End`, `PPage`, `NPage`, `IC`, `DC`, `F1`
    /// to `F12`, or `C-a` to `C-z`, in any case.
    #[arg(long = "key", value_parser = parse_input_key)]
    keys: Vec<TerminalInputKey>,
    /// Press Enter after the text and keys.
    #[arg(long)]
    enter: bool,
    /// A pane of the session, such as `%3`, or a herdr-core terminal such as `t3`; defaults to
    /// the pane the session shows.
    #[arg(long, value_parser = parse_pane)]
    pane: Option<TerminalPaneId>,
    /// A configured `[remote] hosts` alias that runs the session.
    #[arg(long, value_parser = parse_remote_host)]
    host: Option<RemoteHost>,
}

#[derive(Debug, Args)]
pub(super) struct RunArguments {
    #[command(flatten)]
    target: RunTarget,
    /// An existing absolute directory for a new session; defaults to the project's directory or
    /// the home directory.
    #[arg(long = "dir", value_parser = parse_directory, conflicts_with = "session")]
    directory: Option<ProjectPath>,
    /// A configured `[remote] hosts` alias whose own Mimux runs the command.
    #[arg(long, value_parser = parse_remote_host)]
    host: Option<RemoteHost>,
    /// Type into the session even when its pane runs something other than a shell.
    #[arg(long, conflicts_with_all = ["project", "scratch"])]
    allow_busy: bool,
    /// Print the session, its pane, and whether the command started it as JSON.
    #[arg(long)]
    json: bool,
    /// The command line after `--`: its words, joined with spaces, are typed into the shell as
    /// written, so the shell expands and splits them again.
    #[arg(last = true, required = true, num_args = 1.., value_name = "COMMAND")]
    command: Vec<String>,
}

#[derive(Debug, Args)]
#[group(required = true, multiple = false)]
struct RunTarget {
    /// Start a new session of this project under its first free session name.
    #[arg(long, value_parser = parse_project_id)]
    project: Option<ProjectId>,
    /// Type into the pane this running session shows, which must run a shell.
    #[arg(long, value_parser = parse_session_name)]
    session: Option<SessionName>,
    /// Start a new session outside every project named BASE or the first free BASE-<n>.
    #[arg(long, value_name = "BASE", value_parser = parse_scratch_base)]
    scratch: Option<ScratchSessionBase>,
}

fn parse_pane(value: &str) -> Result<TerminalPaneId, String> {
    let digits = value.trim_prefix('%');
    digits
        .bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| digits.parse().ok())
        .flatten()
        .map(TerminalPaneId::new)
        .or_else(|| TerminalPaneId::from_herdr_core_address(value))
        .ok_or_else(|| {
            format!(
                "a pane is a tmux pane id such as %3 or a herdr-core terminal such as t3, not \
                 {value:?}"
            )
        })
}

fn parse_line_count(value: &str) -> Result<TerminalCaptureLineCount, String> {
    value
        .parse()
        .ok()
        .and_then(|count| TerminalCaptureLineCount::try_new(count).ok())
        .ok_or_else(|| {
            format!(
                "a capture reads from 1 to {} lines",
                mimux_models::terminal::TERMINAL_CAPTURE_LINES_MAX
            )
        })
}

fn parse_input_text(value: &str) -> Result<TerminalInputText, String> {
    TerminalInputText::try_new(value.to_owned()).map_err(|error| error.to_string())
}

fn parse_input_key(value: &str) -> Result<TerminalInputKey, String> {
    value
        .parse()
        .map_err(|error: mimux_models::terminal::TerminalInputKeyError| error.to_string())
}

fn pane_label(pane_id: u32) -> String {
    format!("%{pane_id}")
}

#[derive(Serialize)]
struct SessionPanesJson {
    session_name: String,
    attached_clients: u32,
    panes: Vec<PaneJson>,
}

#[derive(Serialize)]
struct PaneJson {
    pane_id: String,
    window_index: u32,
    active: bool,
    pid: u32,
    foreground_command: String,
    foreground_shell: bool,
    current_directory: Option<String>,
    title: Option<String>,
}

fn sessions_json(sessions: Vec<pb::TerminalSessionPanes>) -> Vec<SessionPanesJson> {
    sessions
        .into_iter()
        .map(|session| SessionPanesJson {
            session_name: session.session_name,
            attached_clients: session.attached_clients,
            panes: session
                .panes
                .into_iter()
                .map(|pane| PaneJson {
                    pane_id: pane_label(pane.pane_id),
                    window_index: pane.window_index,
                    active: pane.active,
                    pid: pane.pid,
                    foreground_command: pane.foreground_command,
                    foreground_shell: pane.foreground_shell,
                    current_directory: pane.current_directory,
                    title: pane.title,
                })
                .collect(),
        })
        .collect()
}

pub(super) async fn panes(
    port: ConfiguredServerPort,
    arguments: PanesArguments,
) -> Result<Outcome, Error> {
    let client = rpc::connect(port).await?;
    let list = async || {
        client
            .terminal_sessions()
            .list_terminal_panes(host_request(pb::ListTerminalPanesRequest {
                host: arguments.host.as_ref().map(ToString::to_string),
            }))
            .await
            .map(|listed| listed.into_inner().sessions)
            .map_err(|status| rpc::error(&status))
    };
    if arguments.json && pane_listing::repeat_requested(|name| std::env::var(name).ok()) {
        let executable = std::env::current_exe()
            .ok()
            .and_then(StartedExecutable::from_path);
        let replaced = || executable.as_ref().is_some_and(StartedExecutable::replaced);
        return repeat_listings(
            input_lines(),
            tokio::io::stdout(),
            list,
            replaced,
            pane_listing::TERMINAL_PANES_REQUEST_WAIT_MAX,
        )
        .await;
    }
    let sessions = list().await?;
    if arguments.json {
        return Outcome::json(ExitCode::Success, &sessions_json(sessions));
    }
    let mut lines = Vec::new();
    for session in sessions {
        lines.push(format!(
            "{} ({} attached)",
            session.session_name, session.attached_clients
        ));
        lines.extend(session.panes.into_iter().map(pane_line));
    }
    Ok(Outcome {
        code: ExitCode::Success,
        stdout: lines.into_iter().map(|line| line + "\n").collect(),
        stderr: String::new(),
    })
}

/// One pane as `%3 window 1 active cargo /home/ana/projects "title"`.
fn pane_line(pane: pb::TerminalPane) -> String {
    format!(
        "  {} window {}{} {} {}{}",
        pane_label(pane.pane_id),
        pane.window_index,
        if pane.active { " active" } else { "" },
        if pane.foreground_command.is_empty() {
            "-"
        } else {
            &pane.foreground_command
        },
        pane.current_directory.as_deref().unwrap_or("-"),
        pane.title.map_or_default(|title| format!(" \"{title}\"")),
    )
}

/// Writes the panes `list` reads as one line of JSON for each of `requests`, until they end, none
/// comes for `request_wait_max`, as when the reader left without closing them, the output's
/// reader leaves, or, after the first listing, `replaced` tells that an update replaced the Mimux
/// this process runs, so the reader's next command runs the installed one. A listing that fails
/// ends them with its failure, which the reader learns from the exit status as it does after one
/// listing.
async fn repeat_listings(
    mut requests: mpsc::Receiver<()>,
    mut output: impl AsyncWrite + Unpin,
    list: impl AsyncFn() -> Result<Vec<pb::TerminalSessionPanes>, Error>,
    replaced: impl Fn() -> bool,
    request_wait_max: Duration,
) -> Result<Outcome, Error> {
    let mut listed = false;
    while let Ok(Some(())) = tokio::time::timeout(request_wait_max, requests.recv()).await
        && !(listed && replaced())
    {
        let mut line = serde_json::to_vec(&sessions_json(list().await?)).map_err(|error| {
            Error::Unexpected(format!("serializing JSON output failed: {error}"))
        })?;
        line.push(b'\n');
        if output.write_all(&line).await.is_err() || output.flush().await.is_err() {
            break;
        }
        listed = true;
    }
    Ok(Outcome::silent())
}

/// The file a process runs from as it was when the process started, which tells once installing
/// an update replaced it.
struct StartedExecutable {
    path: PathBuf,
    modified: SystemTime,
    bytes: u64,
}

impl StartedExecutable {
    fn from_path(path: PathBuf) -> Option<Self> {
        let (modified, bytes) = file_version(&path)?;
        Some(Self {
            path,
            modified,
            bytes,
        })
    }

    fn replaced(&self) -> bool {
        file_version(&self.path) != Some((self.modified, self.bytes))
    }
}

fn file_version(path: &Path) -> Option<(SystemTime, u64)> {
    let metadata = std::fs::metadata(path).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

/// Reports each line standard input carries, read on a detached thread, since Tokio's standard
/// input reads block runtime shutdown until they return. The channel closes at the end of input.
fn input_lines() -> mpsc::Receiver<()> {
    let (lines, received) = mpsc::channel(LISTING_REQUESTS_QUEUE_MAX);
    std::thread::spawn(move || {
        for byte in std::io::stdin().lock().bytes() {
            match byte {
                Ok(b'\n') if lines.blocking_send(()).is_err() => return,
                Ok(_) => {}
                Err(_) => return,
            }
        }
    });
    received
}

pub(super) async fn capture(
    port: ConfiguredServerPort,
    arguments: CaptureArguments,
) -> Result<Outcome, Error> {
    let client = rpc::connect(port).await?;
    let captured = client
        .terminal_sessions()
        .capture_terminal_session(host_request(pb::CaptureTerminalSessionRequest {
            session_name: arguments.session.to_string(),
            host: arguments.host.as_ref().map(ToString::to_string),
            pane_id: arguments.pane.map(TerminalPaneId::get),
            line_count: arguments.lines.map(|lines| lines.get().into()),
        }))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner();
    if arguments.json {
        return Outcome::json(
            ExitCode::Success,
            &serde_json::json!({
                "session_name": arguments.session.to_string(),
                "pane_id": pane_label(captured.pane_id),
                "text": captured.text,
                "truncated": captured.truncated,
            }),
        );
    }
    Ok(Outcome {
        code: ExitCode::Success,
        stdout: captured.text,
        stderr: if captured.truncated {
            "mimux: the text exceeded the server's bound, so earlier lines were dropped\n"
                .to_owned()
        } else {
            String::new()
        },
    })
}

pub(super) async fn send(
    port: ConfiguredServerPort,
    arguments: SendArguments,
) -> Result<Outcome, Error> {
    let SendArguments {
        session,
        text,
        keys,
        enter,
        pane,
        host,
    } = arguments;
    let input = TerminalPaneInput::try_new(text, keys, enter)
        .map_err(|error| Error::InvalidInvocation(error.to_string()))?;
    let client = rpc::connect(port).await?;
    let pane = client
        .terminal_sessions()
        .send_terminal_input(host_request(pb::SendTerminalInputRequest {
            session_name: session.to_string(),
            host: host.as_ref().map(ToString::to_string),
            pane_id: pane.map(TerminalPaneId::get),
            text: input.text().map(|text| text.as_ref().to_owned()),
            keys: input.keys().iter().map(ToString::to_string).collect(),
            submit: input.submit(),
        }))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner()
        .pane_id;
    Ok(Outcome::success(format!(
        "Typed into {session} {}",
        pane_label(pane)
    )))
}

pub(super) async fn run(
    port: ConfiguredServerPort,
    arguments: RunArguments,
) -> Result<Outcome, Error> {
    let RunArguments {
        target,
        directory,
        host,
        allow_busy,
        json,
        command,
    } = arguments;
    let command = TerminalCommandLine::try_new(command.join(" "))
        .map_err(|error| Error::InvalidInvocation(error.to_string()))?;
    let target = match target {
        RunTarget {
            project: Some(project),
            ..
        } => run_terminal_command_request::Target::ProjectId(project.into_inner()),
        RunTarget {
            session: Some(session),
            ..
        } => run_terminal_command_request::Target::SessionName(session.into_inner()),
        RunTarget {
            scratch: Some(base),
            ..
        } => run_terminal_command_request::Target::ScratchNameBase(
            base.as_session_name().to_string(),
        ),
        RunTarget { .. } => {
            return Err(Error::InvalidInvocation(
                "name --project, --session, or --scratch".to_owned(),
            ));
        }
    };
    let client = rpc::connect(port).await?;
    let ran = client
        .terminal_sessions()
        .run_terminal_command(host_request(pb::RunTerminalCommandRequest {
            host: host.as_ref().map(ToString::to_string),
            target: Some(target),
            directory: directory.map(|directory| directory.to_string()),
            command: command.as_ref().to_owned(),
            busy_allowed: allow_busy,
            posix_shell_required: false,
            idle_session_name: None,
        }))
        .await
        .map_err(|status| run_error(&status, host.as_ref()))?
        .into_inner();
    if json {
        return Outcome::json(
            ExitCode::Success,
            &serde_json::json!({
                "session_name": ran.session_name,
                "pane_id": pane_label(ran.pane_id),
                "created": ran.created,
            }),
        );
    }
    Ok(Outcome::success(format!(
        "Ran in {} session {}, pane {}",
        if ran.created { "new" } else { "existing" },
        ran.session_name,
        pane_label(ran.pane_id)
    )))
}

/// Names the session a run started without typing its command, which a retry would not reuse.
pub(super) fn run_error(status: &tonic::Status, host: Option<&RemoteHost>) -> Error {
    let error = mimux_client::RpcError::from_status(status);
    match error
        .detail()
        .and_then(|detail| detail.session_name.as_deref())
    {
        Some(session) if error.reason() == Some(pb::ErrorReason::TerminalCommandNotTyped) => {
            let host = host.map_or_default(|host| format!(" --host {host}"));
            Error::Conflict(format!(
                "{}; read it with `mimux terminal capture {session}{host}` before running the \
                 command again",
                error.message()
            ))
        }
        _ => rpc::error(status),
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser as _;
    use mimux_models::TerminalNamedKey;

    use super::*;
    use crate::{
        cli::{Cli, Command},
        terminal::{TerminalArgs, TerminalCommand},
    };

    fn parse(arguments: &[&str]) -> Option<TerminalCommand> {
        let cli = Cli::try_parse_from(std::iter::once("mimux").chain(arguments.iter().copied()));
        match cli.ok()?.command {
            Command::Terminal(TerminalArgs { command }) => Some(command),
            _ => None,
        }
    }

    fn capture(arguments: &[&str]) -> Option<CaptureArguments> {
        match parse(arguments)? {
            TerminalCommand::Capture(capture) => Some(capture),
            _ => None,
        }
    }

    fn send(arguments: &[&str]) -> Option<SendArguments> {
        match parse(arguments)? {
            TerminalCommand::Send(send) => Some(send),
            _ => None,
        }
    }

    fn run(arguments: &[&str]) -> Option<RunArguments> {
        match parse(arguments)? {
            TerminalCommand::Run(run) => Some(run),
            _ => None,
        }
    }

    #[test]
    fn capture_and_send_parse_panes_line_counts_text_and_keys() {
        let capture_arguments = capture(&[
            "terminal", "capture", "work", "--pane", "%3", "--lines", "200",
        ])
        .unwrap();
        assert_eq!(capture_arguments.pane, Some(TerminalPaneId::new(3)));
        assert_eq!(
            capture_arguments.lines.map(TerminalCaptureLineCount::get),
            Some(200)
        );
        let terminal = capture(&["terminal", "capture", "work", "--pane", "t1b"]).unwrap();
        assert_eq!(terminal.pane, Some(TerminalPaneId::new(20)));
        for invalid in [
            &["terminal", "capture", "work", "--lines", "0"][..],
            &["terminal", "capture", "work", "--lines", "2001"],
            &["terminal", "capture", "work", "--pane", "%x"],
            &["terminal", "capture", "work", "--pane", "+3"],
            &["terminal", "capture", "bad:name"],
        ] {
            assert!(capture(invalid).is_none(), "{invalid:?}");
        }

        let send_arguments = send(&[
            "terminal",
            "send",
            "work",
            "git status",
            "--key",
            "C-c",
            "--key",
            "pageup",
            "--enter",
        ])
        .unwrap();
        assert_eq!(
            send_arguments.text.as_ref().map(AsRef::as_ref),
            Some("git status")
        );
        assert_eq!(
            send_arguments.keys,
            [
                "C-c".parse::<TerminalInputKey>().unwrap(),
                TerminalInputKey::Named(TerminalNamedKey::PageUp)
            ]
        );
        assert!(send_arguments.enter);
        for invalid in [
            &["terminal", "send", "work", "--key", "Hyper"][..],
            &["terminal", "send", "work", "\u{1b}[A"],
        ] {
            assert!(send(invalid).is_none(), "{invalid:?}");
        }
    }

    #[test]
    fn run_takes_one_target_and_the_command_after_its_separator() {
        let project = run(&[
            "terminal",
            "run",
            "--project",
            "MUX",
            "--dir",
            "/srv/mux",
            "--",
            "cargo",
            "test",
            "--",
            "--nocapture",
        ])
        .unwrap();
        assert_eq!(project.command, ["cargo", "test", "--", "--nocapture"]);
        assert_eq!(
            project.directory.as_ref().map(ProjectPath::as_path),
            Some(std::path::Path::new("/srv/mux"))
        );
        let session = run(&[
            "terminal",
            "run",
            "--session",
            "work",
            "--allow-busy",
            "--",
            "ls",
        ])
        .unwrap();
        assert!(session.allow_busy);
        assert!(run(&["terminal", "run", "--scratch", "agents", "--", "ls"]).is_some());
        for invalid in [
            &["terminal", "run", "--", "ls"][..],
            &[
                "terminal",
                "run",
                "--project",
                "MUX",
                "--session",
                "work",
                "--",
                "ls",
            ],
            &[
                "terminal",
                "run",
                "--session",
                "work",
                "--dir",
                "/srv",
                "--",
                "ls",
            ],
            &[
                "terminal",
                "run",
                "--project",
                "MUX",
                "--allow-busy",
                "--",
                "ls",
            ],
            &[
                "terminal",
                "run",
                "--project",
                "MUX",
                "--dir",
                "relative",
                "--",
                "ls",
            ],
            &["terminal", "run", "--scratch", "scratch-work", "--", "ls"],
            &["terminal", "run", "--project", "MUX"],
        ] {
            assert!(run(invalid).is_none(), "{invalid:?}");
        }
    }

    #[test]
    fn scratch_takes_a_directory_and_an_optional_command_after_its_separator() {
        let scratch = |arguments: &[&str]| match parse(arguments)? {
            TerminalCommand::Scratch {
                directory, command, ..
            } => Some((directory, command)),
            _ => None,
        };
        let (directory, command) = scratch(&[
            "terminal",
            "scratch",
            "shell",
            "--dir",
            "/srv/work",
            "--host",
            "notebook",
            "--",
            "git",
            "status",
        ])
        .unwrap();
        assert_eq!(
            directory.as_ref().map(ProjectPath::as_path),
            Some(std::path::Path::new("/srv/work"))
        );
        assert_eq!(command, ["git", "status"]);
        let (directory, command) = scratch(&["terminal", "scratch", "shell"]).unwrap();
        assert!(directory.is_none() && command.is_empty());
        assert!(scratch(&["terminal", "scratch", "shell", "--dir", "relative"]).is_none());
    }

    #[test]
    fn a_run_that_started_a_session_without_typing_names_it() {
        use prost::Message as _;

        let detail = pb::ErrorDetail {
            reason: pb::ErrorReason::TerminalCommandNotTyped.into(),
            session_name: Some("work-1".to_owned()),
            ..pb::ErrorDetail::default()
        };
        let status = tonic::Status::with_details(
            tonic::Code::Aborted,
            "session work-1 started, but the command was not typed into it",
            detail.encode_to_vec().into(),
        );
        let error = run_error(&status, None);
        assert_eq!(error.exit_code(), ExitCode::Conflict);
        assert!(
            error
                .to_string()
                .contains("; read it with `mimux terminal capture work-1` before"),
            "{error}"
        );
        let notebook = RemoteHost::try_new("notebook".to_owned()).unwrap();
        assert!(
            run_error(&status, Some(&notebook))
                .to_string()
                .contains("`mimux terminal capture work-1 --host notebook`"),
        );
    }

    #[test]
    fn session_verbs_take_a_host() {
        let notebook = Some(RemoteHost::try_new("notebook".to_owned()).unwrap());
        for arguments in [
            &["terminal", "list", "--host", "notebook"][..],
            &["terminal", "check", "work", "--host", "notebook"],
            &["terminal", "scratch", "agents", "--host", "notebook"],
            &["terminal", "delete", "work", "--host", "notebook"],
        ] {
            let host = match parse(arguments).unwrap() {
                TerminalCommand::List { host, .. }
                | TerminalCommand::Check { host, .. }
                | TerminalCommand::Scratch { host, .. }
                | TerminalCommand::Delete { host, .. } => host,
                _ => None,
            };
            assert_eq!(host, notebook, "{arguments:?}");
        }
        let panes = match parse(&["terminal", "panes", "--host", "notebook", "--json"]).unwrap() {
            TerminalCommand::Panes(panes) => Some(panes),
            _ => None,
        }
        .unwrap();
        assert_eq!(panes.host, notebook);
        assert!(panes.json);
    }

    const REQUEST_WAIT_MAX: Duration = pane_listing::TERMINAL_PANES_REQUEST_WAIT_MAX;

    fn listed(session: &str) -> Vec<pb::TerminalSessionPanes> {
        vec![pb::TerminalSessionPanes {
            session_name: session.to_owned(),
            attached_clients: 1,
            panes: vec![pb::TerminalPane {
                pane_id: 3,
                active: true,
                foreground_command: "vim".to_owned(),
                ..pb::TerminalPane::default()
            }],
        }]
    }

    #[tokio::test]
    async fn repeated_listings_answer_each_request_with_one_line_until_the_requests_end() {
        let (requests, received) = mpsc::channel(2);
        requests.send(()).await.unwrap();
        requests.send(()).await.unwrap();
        drop(requests);
        let listings = std::cell::Cell::new(0_u32);
        let mut output = Vec::new();
        let outcome = repeat_listings(
            received,
            &mut output,
            async || {
                listings.set(listings.get() + 1);
                Ok(listed(&format!("work-{}", listings.get())))
            },
            || false,
            REQUEST_WAIT_MAX,
        )
        .await
        .unwrap();
        assert_eq!(outcome.code, ExitCode::Success);
        assert_eq!(outcome.stdout, "");
        let lines: Vec<serde_json::Value> = std::str::from_utf8(&output)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0][0]["session_name"], "work-1");
        assert_eq!(lines[1][0]["session_name"], "work-2");
        assert_eq!(lines[1][0]["panes"][0]["pane_id"], "%3");
    }

    #[tokio::test]
    async fn a_repeated_listing_that_fails_ends_with_its_failure() {
        let (requests, received) = mpsc::channel(1);
        requests.send(()).await.unwrap();
        let ended = repeat_listings(
            received,
            Vec::new(),
            async || Err(Error::Unavailable("the server is not running".to_owned())),
            || false,
            REQUEST_WAIT_MAX,
        )
        .await;
        assert!(matches!(ended, Err(Error::Unavailable(_))));
    }

    #[tokio::test]
    async fn a_repeated_listing_whose_mimux_was_replaced_ends_before_its_second_listing() {
        let (requests, received) = mpsc::channel(3);
        for _ in 0..3 {
            requests.send(()).await.unwrap();
        }
        let mut output = Vec::new();
        repeat_listings(
            received,
            &mut output,
            async || Ok(listed("work")),
            || true,
            REQUEST_WAIT_MAX,
        )
        .await
        .unwrap();
        assert_eq!(
            std::str::from_utf8(&output).unwrap().lines().count(),
            1,
            "a command that just started lists once, whatever its file looks like"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_repeated_listing_ends_by_itself_once_no_request_comes_within_its_wait() {
        let (requests, received) = mpsc::channel(1);
        let later = REQUEST_WAIT_MAX * 3 / 4;
        let reader = async {
            requests.send(()).await.unwrap();
            tokio::time::sleep(later).await;
            requests.send(()).await.unwrap();
            // The reader leaves without closing its requests.
            tokio::time::sleep(REQUEST_WAIT_MAX * 2).await;
        };
        let started = tokio::time::Instant::now();
        let mut output = Vec::new();
        let outcome = tokio::select! {
            outcome = repeat_listings(
                received,
                &mut output,
                async || Ok(listed("work")),
                || false,
                REQUEST_WAIT_MAX,
            ) => outcome.unwrap(),
            () = reader => panic!("the command outlasted twice its wait for a request"),
        };
        assert_eq!(outcome.code, ExitCode::Success);
        assert_eq!(
            std::str::from_utf8(&output).unwrap().lines().count(),
            2,
            "a request within the wait is answered and starts the wait again"
        );
        assert_eq!(started.elapsed(), later + REQUEST_WAIT_MAX);
    }

    #[test]
    fn an_executable_counts_as_replaced_once_its_file_changes_or_goes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("mimux");
        std::fs::write(&path, "one build").unwrap();
        let started = StartedExecutable::from_path(path.clone()).unwrap();
        assert!(!started.replaced());

        let next = directory.path().join("mimux.next");
        std::fs::write(&next, "another build").unwrap();
        std::fs::rename(next, &path).unwrap();
        assert!(started.replaced());

        std::fs::remove_file(path).unwrap();
        assert!(started.replaced());
    }
}
