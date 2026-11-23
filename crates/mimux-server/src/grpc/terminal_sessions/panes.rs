//! Lists, reads, and types into tmux panes or herdr-core terminals, runs commands in their
//! shells, and starts projects' tools in their tabs, on this machine or through a configured
//! host's own Mimux.

use std::fmt::Display;

use mimux_application::terminal::{
    capture_terminal_session::{
        self, CaptureTerminalSession, CaptureTerminalSessionError, CaptureTerminalSessionOk,
    },
    ensure_terminal_tool_session::{
        self, EnsureTerminalToolSession, EnsureTerminalToolSessionError,
        EnsureTerminalToolSessionOk, TerminalToolStart,
    },
    list_terminal_panes::{self, ListTerminalPanes, ListTerminalPanesError},
    run_terminal_command::{
        self, RunTerminalCommand, RunTerminalCommandError, RunTerminalCommandOk,
        RunTerminalCommandTarget,
    },
    send_terminal_input::{self, SendTerminalInput, SendTerminalInputError},
};
use mimux_models::{
    ProjectId, ProjectPath, RemoteHost, ScratchSessionBase, SessionName, host_path,
    terminal::{
        TERMINAL_INPUT_KEYS_MAX, TerminalCaptureLineCount, TerminalCommandLine, TerminalInputKey,
        TerminalInputText, TerminalPaneInput, TerminalSessionPanes,
    },
    terminal_activity::TerminalPaneId,
};
use mimux_wire::{
    host_forward::HostForwardMethod,
    pb::{self, ErrorDetail, ErrorReason, run_terminal_command_request},
    terminal_activity::decode_tool,
};
use prost::Message as _;
use tonic::{Code, Response, Status};

use crate::{
    grpc::{error_detail, host_forward, invalid_argument, logged_status},
    mux::{LocalPanes, PaneServer},
    state::AppState,
};

pub(super) async fn list(
    mut request: pb::ListTerminalPanesRequest,
    state: &AppState,
) -> Result<Response<pb::ListTerminalPanesResponse>, Status> {
    if let Some(host) = request.host.take() {
        return forward(state, host, HostForwardMethod::ListTerminalPanes, &request).await;
    }
    let sessions = list_terminal_panes::execute(ListTerminalPanes, &state.local_panes)
        .await
        .map_err(|error| match error {
            ListTerminalPanesError::UnsupportedLifecycle => {
                Status::failed_precondition(error.to_string())
            }
            ListTerminalPanesError::Panes(_) => unavailable("listing terminal panes", &error),
        })?;
    let server = state.local_panes.as_ref().and_then(LocalPanes::server);
    let (tmux_socket_path, herdr_core_socket_path) = match server {
        Some(PaneServer::Tmux(socket)) => (Some(host_path::to_text(&socket)), None),
        Some(PaneServer::HerdrCore(socket)) => (None, Some(host_path::to_text(&socket))),
        None => (None, None),
    };
    Ok(Response::new(pb::ListTerminalPanesResponse {
        sessions: sessions.into_iter().map(session_panes).collect(),
        tmux_socket_path,
        herdr_core_socket_path,
    }))
}

pub(super) async fn capture(
    mut request: pb::CaptureTerminalSessionRequest,
    state: &AppState,
) -> Result<Response<pb::CaptureTerminalSessionResponse>, Status> {
    if let Some(host) = request.host.take() {
        return forward(
            state,
            host,
            HostForwardMethod::CaptureTerminalSession,
            &request,
        )
        .await;
    }
    let session_name =
        SessionName::try_new(request.session_name).map_err(|_| invalid_argument("session_name"))?;
    let line_count = request
        .line_count
        .map(TerminalCaptureLineCount::try_new)
        .transpose()
        .map_err(|error| rejected(&error))?;
    let CaptureTerminalSessionOk {
        pane,
        text,
        truncated,
    } = capture_terminal_session::execute(
        CaptureTerminalSession {
            session_name,
            pane: request.pane_id.map(TerminalPaneId::new),
            line_count,
        },
        &state.local_panes,
    )
    .await
    .map_err(|error| match error {
        CaptureTerminalSessionError::UnsupportedLifecycle => {
            Status::failed_precondition(error.to_string())
        }
        CaptureTerminalSessionError::NotFound(_) => Status::not_found(error.to_string()),
        CaptureTerminalSessionError::Panes(_) => unavailable("capturing a terminal pane", &error),
    })?;
    Ok(Response::new(pb::CaptureTerminalSessionResponse {
        pane_id: pane.get(),
        text,
        truncated,
    }))
}

pub(super) async fn send(
    mut request: pb::SendTerminalInputRequest,
    state: &AppState,
) -> Result<Response<pb::SendTerminalInputResponse>, Status> {
    if let Some(host) = request.host.take() {
        return forward(state, host, HostForwardMethod::SendTerminalInput, &request).await;
    }
    let session_name =
        SessionName::try_new(request.session_name).map_err(|_| invalid_argument("session_name"))?;
    let text = request
        .text
        .map(TerminalInputText::try_new)
        .transpose()
        .map_err(|error| rejected(&error))?;
    // One key past the bound is enough for the input to refuse the rest.
    let keys = request
        .keys
        .iter()
        .take(TERMINAL_INPUT_KEYS_MAX + 1)
        .map(|key| key.parse::<TerminalInputKey>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| rejected(&error))?;
    let input =
        TerminalPaneInput::try_new(text, keys, request.submit).map_err(|error| rejected(&error))?;
    let pane = send_terminal_input::execute(
        SendTerminalInput {
            session_name,
            pane: request.pane_id.map(TerminalPaneId::new),
            input,
        },
        &state.local_panes,
    )
    .await
    .map_err(|error| match error {
        SendTerminalInputError::UnsupportedLifecycle => {
            Status::failed_precondition(error.to_string())
        }
        SendTerminalInputError::NotFound(_) => Status::not_found(error.to_string()),
        SendTerminalInputError::Panes(_) => unavailable("typing into a terminal pane", &error),
    })?;
    Ok(Response::new(pb::SendTerminalInputResponse {
        pane_id: pane.get(),
    }))
}

pub(super) async fn run(
    mut request: pb::RunTerminalCommandRequest,
    state: &AppState,
) -> Result<Response<pb::RunTerminalCommandResponse>, Status> {
    if let Some(host) = request.host.take() {
        let response: Response<pb::RunTerminalCommandResponse> =
            forward(state, host, HostForwardMethod::RunTerminalCommand, &request).await?;
        if response.get_ref().created {
            state.remote_hosts.request_listing();
        }
        return Ok(response);
    }
    let command =
        TerminalCommandLine::try_new(request.command).map_err(|error| rejected(&error))?;
    let directory = request
        .directory
        .map(|directory| ProjectPath::try_new(directory.into()))
        .transpose()
        .map_err(|_| invalid_argument("directory"))?;
    let idle_session = request
        .idle_session_name
        .map(SessionName::try_new)
        .transpose()
        .map_err(|_| invalid_argument("idle_session_name"))?;
    let target = match request.target {
        Some(run_terminal_command_request::Target::ProjectId(project)) => {
            RunTerminalCommandTarget::Project {
                project: ProjectId::try_new(project).map_err(|_| invalid_argument("project_id"))?,
                directory,
                idle_session,
            }
        }
        _ if idle_session.is_some() => {
            return Err(rejected(
                &"an idle session applies only to a project's command",
            ));
        }
        Some(run_terminal_command_request::Target::ScratchNameBase(base)) => {
            RunTerminalCommandTarget::Scratch {
                base: SessionName::try_new(base)
                    .ok()
                    .and_then(|base| ScratchSessionBase::try_new(base).ok())
                    .ok_or_else(|| invalid_argument("scratch_name_base"))?,
                directory,
            }
        }
        Some(run_terminal_command_request::Target::SessionName(session_name)) => {
            if directory.is_some() {
                return Err(rejected(&"a directory applies only to a new session"));
            }
            RunTerminalCommandTarget::Session {
                session_name: SessionName::try_new(session_name)
                    .map_err(|_| invalid_argument("session_name"))?,
                busy_allowed: request.busy_allowed,
            }
        }
        None => return Err(rejected(&"name a project, a scratch base, or a session")),
    };
    let RunTerminalCommandOk {
        session_name,
        pane,
        created,
    } = run_terminal_command::execute(
        RunTerminalCommand {
            target,
            command,
            posix_shell_required: request.posix_shell_required,
        },
        &state.db,
        state.terminal.clone(),
        &state.local_panes,
        &state.file_system,
    )
    .await
    .map_err(|error| run_terminal_command_status(&error))?;
    Ok(Response::new(pb::RunTerminalCommandResponse {
        session_name: session_name.into_inner(),
        pane_id: pane.get(),
        created,
    }))
}

fn run_terminal_command_status(error: &RunTerminalCommandError) -> Status {
    match error {
        RunTerminalCommandError::ProjectNotFound(project) => described_status(
            Code::NotFound,
            error,
            &ErrorDetail {
                project_id: Some(project.to_string()),
                ..error_detail(ErrorReason::ProjectNotFound)
            },
        ),
        RunTerminalCommandError::SessionNotFound(_) => Status::not_found(error.to_string()),
        RunTerminalCommandError::UnsupportedLifecycle
        | RunTerminalCommandError::ProjectPaused(_)
        | RunTerminalCommandError::BaseOwned { .. } => {
            Status::failed_precondition(error.to_string())
        }
        RunTerminalCommandError::Busy { session, .. } => described_status(
            Code::FailedPrecondition,
            error,
            &ErrorDetail {
                session_name: Some(session.to_string()),
                ..error_detail(ErrorReason::TerminalSessionBusy)
            },
        ),
        RunTerminalCommandError::NotPosixShell { session, .. } => described_status(
            Code::FailedPrecondition,
            error,
            &ErrorDetail {
                session_name: Some(session.to_string()),
                ..error_detail(ErrorReason::TerminalShellNotPosix)
            },
        ),
        RunTerminalCommandError::NewSessionNotPosixShell { .. } => described_status(
            Code::FailedPrecondition,
            error,
            &error_detail(ErrorReason::TerminalShellNotPosix),
        ),
        RunTerminalCommandError::DirectoryNotFound(directory) => described_status(
            Code::FailedPrecondition,
            error,
            &ErrorDetail {
                path: Some(directory.to_string()),
                ..error_detail(ErrorReason::NotDirectory)
            },
        ),
        RunTerminalCommandError::HomeUnavailable => described_status(
            Code::FailedPrecondition,
            error,
            &error_detail(ErrorReason::NotDirectory),
        ),
        RunTerminalCommandError::NamesTaken => Status::aborted(error.to_string()),
        RunTerminalCommandError::DirectoryUnreadable { .. } => logged_status(
            "reading a new session's directory failed",
            &causes(error),
            Code::Internal,
            "the new session's directory could not be read",
            error_detail(ErrorReason::Unexpected),
        ),
        RunTerminalCommandError::Unexpected(_) => logged_status(
            "reading projects for a command failed",
            &causes(error),
            Code::Internal,
            "the command's session could not be chosen",
            error_detail(ErrorReason::Unexpected),
        ),
        RunTerminalCommandError::StartedUntyped { session, .. } => {
            tracing::warn!(
                context = "typing a command into a new session failed",
                error = %causes(error),
                "gRPC request failed"
            );
            described_status(
                Code::Aborted,
                error,
                &ErrorDetail {
                    session_name: Some(session.to_string()),
                    ..error_detail(ErrorReason::TerminalCommandNotTyped)
                },
            )
        }
        RunTerminalCommandError::Terminal(_)
        | RunTerminalCommandError::Worker(_)
        | RunTerminalCommandError::Panes(_)
        | RunTerminalCommandError::Typing { .. } => {
            unavailable("running a terminal command", error)
        }
    }
}

pub(super) async fn ensure_tool_session(
    mut request: pb::EnsureTerminalToolSessionRequest,
    state: &AppState,
) -> Result<Response<pb::EnsureTerminalToolSessionResponse>, Status> {
    if let Some(host) = request.host.take() {
        let response: Response<pb::EnsureTerminalToolSessionResponse> = forward(
            state,
            host,
            HostForwardMethod::EnsureTerminalToolSession,
            &request,
        )
        .await?;
        if response.get_ref().created {
            state.remote_hosts.request_listing();
        }
        return Ok(response);
    }
    let session =
        SessionName::try_new(request.session_name).map_err(|_| invalid_argument("session_name"))?;
    let tool = decode_tool(request.tool).ok_or_else(|| invalid_argument("tool"))?;
    let EnsureTerminalToolSessionOk {
        session_name,
        created,
        start,
    } = ensure_terminal_tool_session::execute(
        EnsureTerminalToolSession {
            session,
            tool,
            lifecycle: state.active_terminal_shell_lifecycle,
        },
        &state.db,
        state.terminal.clone(),
        &state.local_panes,
        &state.file_system,
        &state.git,
    )
    .await
    .map_err(|error| ensure_tool_session_status(&error))?;
    let start = match start {
        TerminalToolStart::Running => pb::TerminalToolStart::Running,
        TerminalToolStart::Started => pb::TerminalToolStart::Started,
        TerminalToolStart::OtherProgramInFront => pb::TerminalToolStart::OtherProgramInFront,
    };
    Ok(Response::new(pb::EnsureTerminalToolSessionResponse {
        session_name: session_name.into_inner(),
        created,
        start: start.into(),
    }))
}

fn ensure_tool_session_status(error: &EnsureTerminalToolSessionError) -> Status {
    match error {
        EnsureTerminalToolSessionError::SessionOutsideProjects(session) => described_status(
            Code::NotFound,
            error,
            &ErrorDetail {
                session_name: Some(session.to_string()),
                ..error_detail(ErrorReason::ProjectNotFound)
            },
        ),
        EnsureTerminalToolSessionError::UnsupportedLifecycle
        | EnsureTerminalToolSessionError::SessionIsCompanion(_)
        | EnsureTerminalToolSessionError::UntypableDirectory { .. } => {
            Status::failed_precondition(error.to_string())
        }
        EnsureTerminalToolSessionError::DirectoryNotFound(directory) => described_status(
            Code::FailedPrecondition,
            error,
            &ErrorDetail {
                path: Some(directory.to_string()),
                ..error_detail(ErrorReason::NotDirectory)
            },
        ),
        EnsureTerminalToolSessionError::StartedUntyped { session, .. } => {
            tracing::warn!(
                context = "typing a tool's command into its new companion failed",
                error = %causes(error),
                "gRPC request failed"
            );
            described_status(
                Code::Aborted,
                error,
                &ErrorDetail {
                    session_name: Some(session.to_string()),
                    ..error_detail(ErrorReason::TerminalCommandNotTyped)
                },
            )
        }
        EnsureTerminalToolSessionError::DirectoryUnreadable { .. }
        | EnsureTerminalToolSessionError::GitProjects { .. }
        | EnsureTerminalToolSessionError::Unexpected(_) => logged_status(
            "opening a tool's companion failed",
            &causes(error),
            Code::Internal,
            "the tool's companion could not be opened",
            error_detail(ErrorReason::Unexpected),
        ),
        EnsureTerminalToolSessionError::Terminal(_)
        | EnsureTerminalToolSessionError::Worker(_)
        | EnsureTerminalToolSessionError::Panes(_)
        | EnsureTerminalToolSessionError::Typing { .. } => {
            unavailable("opening a tool's companion", error)
        }
    }
}

/// A status whose message is `error`'s own text, for failures that name what they refer to.
fn described_status(code: Code, error: &impl Display, detail: &ErrorDetail) -> Status {
    Status::with_details(code, error.to_string(), detail.encode_to_vec().into())
}

/// Relays a request whose host this server cleared to `host`'s own Mimux.
async fn forward<Answer: prost::Message + Default>(
    state: &AppState,
    host: String,
    method: HostForwardMethod,
    request: &impl prost::Message,
) -> Result<Response<Answer>, Status> {
    let host = RemoteHost::try_new(host).map_err(|_| invalid_argument("host"))?;
    host_forward::forward(state, &host, method, request)
        .await
        .map(Response::new)
}

fn session_panes(session: TerminalSessionPanes) -> pb::TerminalSessionPanes {
    pb::TerminalSessionPanes {
        session_name: session.session_name.into_inner(),
        attached_clients: session.attached_clients,
        panes: session
            .panes
            .into_iter()
            .map(|pane| {
                let foreground_shell = pane.runs_shell();
                pb::TerminalPane {
                    pane_id: pane.id.get(),
                    window_index: pane.window_index,
                    active: pane.active,
                    pid: pane.pid,
                    foreground_command: pane.foreground_command,
                    foreground_shell,
                    current_directory: pane
                        .current_directory
                        .map(|directory| host_path::to_text(directory.as_path())),
                    title: pane.title.map(|title| title.as_ref().to_owned()),
                }
            })
            .collect(),
    }
}

/// Refuses a request whose field the server's models reject, explaining why.
fn rejected(reason: &impl Display) -> Status {
    Status::with_details(
        Code::InvalidArgument,
        reason.to_string(),
        error_detail(ErrorReason::InvalidArgument)
            .encode_to_vec()
            .into(),
    )
}

fn unavailable(context: &str, error: &(dyn std::error::Error + 'static)) -> Status {
    logged_status(
        context,
        &causes(error),
        Code::Unavailable,
        "the terminal panes are unavailable",
        error_detail(ErrorReason::TerminalUnavailable),
    )
}

/// `error` followed by each error that caused it, for the log.
fn causes(error: &(dyn std::error::Error + 'static)) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}
