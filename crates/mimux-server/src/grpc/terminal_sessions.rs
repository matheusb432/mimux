use std::time::Instant;

use mimux_application::{
    ports::RemoteScratchSessionError,
    terminal::{
        check_remote_terminal_session::{self, CheckRemoteTerminalSession},
        check_terminal_session::{self, CheckTerminalSessionError, CheckTerminalSessionOk},
        delete_remote_terminal_session::{self, DeleteRemoteTerminalSessionError},
        delete_terminal_session::{self, DeleteTerminalSessionError},
        ensure_terminal_session::{self, EnsureTerminalSessionError},
        list_terminal_sessions::{self, ListTerminalSessionsError},
        remote_host_admission,
        resolve_terminal_path::{self, ResolveTerminalPath, ResolveTerminalPathError},
        start_scratch_terminal_session::{
            self, ScratchSessionMachine, StartScratchTerminalSession,
            StartScratchTerminalSessionError,
        },
        wake_remote_host::WakeRemoteHostError,
    },
};
use mimux_models::{
    ProjectPath, RemoteHost, RemoteHostSignOfLife, RemoteHostWakeRefusal, ScratchSessionBase,
    SessionName, host_path,
    terminal::{TerminalCell, TerminalPathKind, TerminalRowCells},
};
use mimux_wire::{
    host_forward::HostForwardMethod,
    pb::{
        self, CheckTerminalSessionRequest, CheckTerminalSessionResponse,
        DeleteTerminalSessionRequest, DeleteTerminalSessionResponse, ErrorDetail, ErrorReason,
        ListTerminalSessionsRequest, ListTerminalSessionsResponse,
        terminal_session_service_server::TerminalSessionService,
    },
};
use prost::Message as _;
use tonic::{Code, Request, Response, Status};

use crate::{
    grpc::{
        ErrorChain, error_detail, files::file_operation_status, host_forward,
        host_unavailable_status, invalid_argument, logged_status, project_checkout_missing_status,
        status, unavailable_hosts,
    },
    remote_hosts::RemoteHosts,
    state::{AppState, CommittedChange},
};

mod catalog;
mod panes;

#[derive(Clone)]
pub(super) struct TerminalSessionApi {
    state: AppState,
}

impl TerminalSessionApi {
    pub(super) const fn new(state: AppState) -> Self {
        Self { state }
    }
}

impl TerminalSessionApi {
    async fn delete_remote_terminal_session(
        &self,
        host: RemoteHost,
        session_name: SessionName,
    ) -> Result<Response<DeleteTerminalSessionResponse>, Status> {
        let remote_hosts = &self.state.remote_hosts;
        // Decided before the host lock, which a scan of a silent host holds for seconds.
        remote_host_admission::admit(&host, &remote_hosts.snapshot())
            .map_err(|error| unavailable_hosts::admission_refused(remote_hosts, error))?;
        let _host_operation = remote_hosts.lock_host_operation(&host).await;
        let contact_started_at = Instant::now();
        let deleted = delete_remote_terminal_session::execute(
            delete_remote_terminal_session::DeleteRemoteTerminalSession {
                host: host.clone(),
                session_name: session_name.clone(),
            },
            &remote_hosts.snapshot(),
            &remote_hosts.client,
            &self.state.database,
        )
        .await;
        if let Err(error) = deleted {
            return Err(match error {
                DeleteRemoteTerminalSessionError::UnknownHost(_) => invalid_argument("host"),
                DeleteRemoteTerminalSessionError::HostUnavailable(unavailable) => {
                    unavailable_hosts::refused(remote_hosts, *unavailable)
                }
                DeleteRemoteTerminalSessionError::HostUnreachable(unreachable) => {
                    let failure = unreachable.failure;
                    let error = anyhow::Error::new(unreachable);
                    match unavailable_hosts::record_unreachable(
                        remote_hosts,
                        &host,
                        contact_started_at,
                        failure,
                        &error,
                    )
                    .await
                    {
                        Some(unavailable) => host_unavailable_status(unavailable),
                        None => logged_status(
                            "deleting remote terminal session failed",
                            &format!("{error:#}"),
                            Code::Unavailable,
                            "terminal session deletion failed",
                            error_detail(ErrorReason::TerminalUnavailable),
                        ),
                    }
                }
                DeleteRemoteTerminalSessionError::NotFound => {
                    Status::not_found("terminal session not found")
                }
                DeleteRemoteTerminalSessionError::Persistence(_) => logged_status(
                    "closing deleted terminal tab failed",
                    &error,
                    Code::Internal,
                    "terminal tab deletion failed",
                    error_detail(ErrorReason::Unexpected),
                ),
                DeleteRemoteTerminalSessionError::Remote(_) => logged_status(
                    "deleting remote terminal session failed",
                    &error,
                    Code::Unavailable,
                    "terminal session deletion failed",
                    error_detail(ErrorReason::TerminalUnavailable),
                ),
            });
        }
        self.state
            .committed_changes
            .publish(CommittedChange::ProjectTerminalTabs);
        remote_hosts.record_deleted(&host, &session_name);
        remote_hosts.observe_sign_of_life(&host, RemoteHostSignOfLife::RemoteOperationSucceeded);
        remote_hosts.request_listing();
        Ok(Response::new(DeleteTerminalSessionResponse {}))
    }
}

#[tonic::async_trait]
impl TerminalSessionService for TerminalSessionApi {
    async fn refresh_remote_hosts(
        &self,
        _request: Request<pb::RefreshRemoteHostsRequest>,
    ) -> Result<Response<pb::RefreshRemoteHostsResponse>, Status> {
        self.state.remote_hosts.request_attempt();
        Ok(Response::new(pb::RefreshRemoteHostsResponse {}))
    }

    async fn wake_remote_host(
        &self,
        request: Request<pb::WakeRemoteHostRequest>,
    ) -> Result<Response<pb::WakeRemoteHostResponse>, Status> {
        let host =
            RemoteHost::try_new(request.into_inner().host).map_err(|_| invalid_argument("host"))?;
        if host == *self.state.local_machine.as_remote_host() {
            return Err(Status::failed_precondition(format!(
                "{host} is this machine, which is awake to take the request"
            )));
        }
        let remote_hosts = self.state.remote_hosts.clone();
        let woken = tokio::task::spawn_blocking(move || remote_hosts.wake(host))
            .await
            .map_err(|error| {
                logged_status(
                    "sending a wake packet failed",
                    &error,
                    Code::Internal,
                    "the wake packet was not sent",
                    error_detail(ErrorReason::Unexpected),
                )
            })?;
        let sent = woken.map_err(wake_remote_host_status)?;
        tracing::info!(interface = %sent.interface, "sent a wake packet");
        Ok(Response::new(pb::WakeRemoteHostResponse {
            interface: sent.interface.to_string(),
        }))
    }

    async fn get_terminal_catalog(
        &self,
        request: Request<pb::GetTerminalCatalogRequest>,
    ) -> Result<Response<pb::GetTerminalCatalogResponse>, Status> {
        catalog::get(request.into_inner(), &self.state).await
    }

    async fn ensure_terminal_session(
        &self,
        request: Request<pb::EnsureTerminalSessionRequest>,
    ) -> Result<Response<pb::EnsureTerminalSessionResponse>, Status> {
        let request = request.into_inner();
        let session =
            mimux_wire::decode_host_session(request.host, request.session_name, "session_name")
                .map_err(|error| invalid_argument(error.field()))?;
        let host = session.host().cloned();
        let remote_hosts = &self.state.remote_hosts;
        if let Some(host) = &host {
            // Decided before the host lock, which a scan of a silent host holds for seconds.
            remote_host_admission::admit(host, &remote_hosts.snapshot())
                .map_err(|error| unavailable_hosts::admission_refused(remote_hosts, error))?;
        }
        let _host_operation = match &host {
            Some(host) => remote_hosts.lock_host_operation(host).await,
            None => None,
        };
        let contact_started_at = Instant::now();
        let observation = ensure_terminal_session::execute(
            session,
            &self.state.db,
            &self.state.active_terminal_shell_lifecycle,
            self.state.terminal.clone(),
            &self.state.file_system,
            &remote_hosts.snapshot(),
            &remote_hosts.client,
        )
        .await
        .map_err(|error| {
            ensure_terminal_session_status(remote_hosts, error, &self.state.local_machine)
        })?;
        if let Some(observation) = observation {
            self.state
                .remote_hosts
                .record_observation(observation, contact_started_at);
        }
        if let Some(host) = &host {
            self.state
                .remote_hosts
                .observe_sign_of_life(host, RemoteHostSignOfLife::RemoteOperationSucceeded);
        }
        Ok(Response::new(pb::EnsureTerminalSessionResponse {}))
    }

    async fn start_scratch_terminal_session(
        &self,
        request: Request<pb::StartScratchTerminalSessionRequest>,
    ) -> Result<Response<pb::StartScratchTerminalSessionResponse>, Status> {
        let request = request.into_inner();
        let base = SessionName::try_new(request.name_base)
            .ok()
            .and_then(|base| ScratchSessionBase::try_new(base).ok())
            .ok_or_else(|| invalid_argument("name_base"))?;
        let directory = request
            .directory
            .map(|directory| ProjectPath::try_new(directory.into()))
            .transpose()
            .map_err(|_| invalid_argument("directory"))?;
        let machine = match request.host {
            None => ScratchSessionMachine::Local { directory },
            Some(host) => ScratchSessionMachine::Remote {
                host: RemoteHost::try_new(host).map_err(|_| invalid_argument("host"))?,
                directory,
            },
        };
        let remote_hosts = &self.state.remote_hosts;
        if let ScratchSessionMachine::Remote { host, .. } = &machine {
            // Decided before the host lock, which a scan of a silent host holds for seconds.
            remote_host_admission::admit(host, &remote_hosts.snapshot())
                .map_err(|error| unavailable_hosts::admission_refused(remote_hosts, error))?;
        }
        let _host_operation = match &machine {
            ScratchSessionMachine::Remote { host, .. } => {
                remote_hosts.lock_host_operation(host).await
            }
            ScratchSessionMachine::Local { .. } => None,
        };
        let remote = match &machine {
            ScratchSessionMachine::Remote { host, .. } => Some(host.clone()),
            ScratchSessionMachine::Local { .. } => None,
        };
        let contact_started_at = Instant::now();
        let started = start_scratch_terminal_session::execute(
            StartScratchTerminalSession { base, machine },
            &self.state.db,
            &self.state.active_terminal_shell_lifecycle,
            self.state.terminal.clone(),
            &self.state.file_system,
            &remote_hosts.snapshot(),
            &remote_hosts.client,
        )
        .await
        .map_err(|error| start_scratch_terminal_session_status(remote_hosts, error))?;
        match started.observation {
            Some(observation) => self
                .state
                .remote_hosts
                .record_observation(observation, contact_started_at),
            None if remote.is_some() => self.state.remote_hosts.request_listing(),
            None => {}
        }
        if let Some(host) = &remote {
            self.state
                .remote_hosts
                .observe_sign_of_life(host, RemoteHostSignOfLife::RemoteOperationSucceeded);
        }
        Ok(Response::new(pb::StartScratchTerminalSessionResponse {
            session_name: started.session_name.into_inner(),
        }))
    }

    async fn delete_terminal_session(
        &self,
        request: Request<DeleteTerminalSessionRequest>,
    ) -> Result<Response<DeleteTerminalSessionResponse>, Status> {
        let request = request.into_inner();
        let session_name = SessionName::try_new(request.session_name)
            .map_err(|_| invalid_argument("session_name"))?;
        if let Some(host) = request.host {
            let host = RemoteHost::try_new(host).map_err(|_| invalid_argument("host"))?;
            return self
                .delete_remote_terminal_session(host, session_name)
                .await;
        }
        let deleted = delete_terminal_session::execute(
            delete_terminal_session::DeleteTerminalSession {
                session_name: session_name.clone(),
            },
            self.state.terminal.clone(),
            &self.state.database,
            &self.state.local_machine,
            &self.state.agents,
        )
        .await
        .map_err(|error| match error {
            DeleteTerminalSessionError::NotFound => Status::not_found("terminal session not found"),
            DeleteTerminalSessionError::Persistence(_) => logged_status(
                "closing deleted terminal tab failed",
                &error,
                Code::Internal,
                "terminal tab deletion failed",
                error_detail(ErrorReason::Unexpected),
            ),
            _ => logged_status(
                "deleting terminal session failed",
                &error,
                Code::Unavailable,
                "terminal session deletion failed",
                error_detail(ErrorReason::TerminalUnavailable),
            ),
        })?;
        if let Some(error) = deleted.agent_threads_close_error {
            tracing::warn!(
                session = %session_name,
                error = format!("{error:#}"),
                "closing a deleted session's finished agent threads failed"
            );
        }
        self.state
            .committed_changes
            .publish(CommittedChange::ProjectTerminalTabs);
        self.state.recent_file_sessions.remove(&session_name);
        Ok(Response::new(DeleteTerminalSessionResponse {}))
    }

    async fn check_terminal_session(
        &self,
        request: Request<CheckTerminalSessionRequest>,
    ) -> Result<Response<CheckTerminalSessionResponse>, Status> {
        let request = request.into_inner();
        let session_name = SessionName::try_new(request.session_name)
            .map_err(|_| invalid_argument("session_name"))?;
        if let Some(host) = request.host {
            let host = RemoteHost::try_new(host).map_err(|_| invalid_argument("host"))?;
            let result = check_remote_terminal_session::execute(
                CheckRemoteTerminalSession { host, session_name },
                &self.state.remote_hosts.snapshot(),
            )
            .map_err(|error| Status::not_found(error.to_string()))?;
            return Ok(Response::new(CheckTerminalSessionResponse {
                live: matches!(result, CheckTerminalSessionOk::Live),
            }));
        }
        let result = check_terminal_session::execute(
            check_terminal_session::CheckTerminalSession {
                session_name: session_name.clone(),
            },
            self.state.active_terminal_shell_lifecycle,
            &self.state.database,
            self.state.terminal.clone(),
        )
        .await
        .map_err(|error| check_terminal_session_status(&error))?;
        if !matches!(result, CheckTerminalSessionOk::Live) {
            self.state.recent_file_sessions.remove(&session_name);
        }
        Ok(Response::new(CheckTerminalSessionResponse {
            live: matches!(result, CheckTerminalSessionOk::Live),
        }))
    }

    async fn resolve_terminal_path(
        &self,
        request: Request<pb::ResolveTerminalPathRequest>,
    ) -> Result<Response<pb::ResolveTerminalPathResponse>, Status> {
        let mut request = request.into_inner();
        if let Some(host) = request.host.take() {
            let host = RemoteHost::try_new(host).map_err(|_| invalid_argument("host"))?;
            return host_forward::forward(
                &self.state,
                &host,
                HostForwardMethod::ResolveTerminalPath,
                &request,
            )
            .await
            .map(Response::new);
        }
        let session_name = SessionName::try_new(request.session_name)
            .map_err(|_| invalid_argument("session_name"))?;
        let row_cells = TerminalRowCells::try_new(request.row_cells)
            .map_err(|_| invalid_argument("row_cells"))?;
        let cell = TerminalCell {
            column: u16::try_from(request.column).map_err(|_| invalid_argument("column"))?,
            row: u16::try_from(request.row).map_err(|_| invalid_argument("row"))?,
        };
        let database = self.state.db.clone();
        let terminal = self.state.terminal.clone();
        let file_system = self.state.file_system;
        let file_name_indexes = std::sync::Arc::clone(&self.state.file_name_indexes);
        let resolved = self
            .state
            .file_operations
            .run(move || async move {
                resolve_terminal_path::execute(
                    ResolveTerminalPath {
                        session_name,
                        row_cells,
                        cell,
                    },
                    &database,
                    terminal,
                    &file_system,
                    file_name_indexes.as_ref(),
                )
                .await
            })
            .await
            .map_err(file_operation_status)?
            .map_err(|error| resolve_terminal_path_status(&error))?;
        Ok(Response::new(pb::ResolveTerminalPathResponse {
            path: resolved.map(|resolved| pb::TerminalPath {
                path: host_path::to_text(resolved.path.as_path()),
                kind: match resolved.kind {
                    TerminalPathKind::File => pb::TerminalPathKind::File,
                    TerminalPathKind::Directory => pb::TerminalPathKind::Directory,
                }
                .into(),
                column_start: resolved.columns.start.into(),
                column_end: resolved.columns.end.into(),
            }),
        }))
    }

    async fn list_terminal_panes(
        &self,
        request: Request<pb::ListTerminalPanesRequest>,
    ) -> Result<Response<pb::ListTerminalPanesResponse>, Status> {
        panes::list(request.into_inner(), &self.state).await
    }

    async fn capture_terminal_session(
        &self,
        request: Request<pb::CaptureTerminalSessionRequest>,
    ) -> Result<Response<pb::CaptureTerminalSessionResponse>, Status> {
        panes::capture(request.into_inner(), &self.state).await
    }

    async fn send_terminal_input(
        &self,
        request: Request<pb::SendTerminalInputRequest>,
    ) -> Result<Response<pb::SendTerminalInputResponse>, Status> {
        panes::send(request.into_inner(), &self.state).await
    }

    async fn run_terminal_command(
        &self,
        request: Request<pb::RunTerminalCommandRequest>,
    ) -> Result<Response<pb::RunTerminalCommandResponse>, Status> {
        panes::run(request.into_inner(), &self.state).await
    }

    async fn ensure_terminal_tool_session(
        &self,
        request: Request<pb::EnsureTerminalToolSessionRequest>,
    ) -> Result<Response<pb::EnsureTerminalToolSessionResponse>, Status> {
        panes::ensure_tool_session(request.into_inner(), &self.state).await
    }

    async fn list_terminal_sessions(
        &self,
        _request: Request<ListTerminalSessionsRequest>,
    ) -> Result<Response<ListTerminalSessionsResponse>, Status> {
        let session_names = list_terminal_sessions::execute(
            list_terminal_sessions::ListTerminalSessions,
            self.state.terminal.clone(),
        )
        .await
        .map_err(|error| list_terminal_sessions_status(&error))?;
        self.state.recent_file_sessions.retain_live(&session_names);
        self.state.remote_hosts.request_listing();
        Ok(Response::new(ListTerminalSessionsResponse {
            session_names: session_names.into_iter().map(String::from).collect(),
            remote_hosts: self
                .state
                .remote_hosts
                .snapshot()
                .into_iter()
                .map(pb::RemoteHostSessions::from)
                .collect(),
        }))
    }
}

fn ensure_terminal_session_status(
    remote_hosts: &RemoteHosts,
    error: EnsureTerminalSessionError,
    local_machine: &mimux_models::MachineName,
) -> Status {
    match error {
        EnsureTerminalSessionError::CheckoutMissing {
            project_id,
            directory,
            host,
        } => project_checkout_missing_status(
            project_id,
            &directory,
            host.as_ref().unwrap_or(local_machine.as_remote_host()),
        ),
        EnsureTerminalSessionError::SessionNotManaged(_) => {
            Status::not_found("no active project owns the session")
        }
        EnsureTerminalSessionError::UnknownHost(_) => invalid_argument("host"),
        EnsureTerminalSessionError::HostUnavailable(unavailable) => {
            unavailable_hosts::refused(remote_hosts, *unavailable)
        }
        EnsureTerminalSessionError::UnsupportedLifecycle => {
            Status::failed_precondition("named session creation requires a multiplexer lifecycle")
        }
        EnsureTerminalSessionError::Unexpected(error) => logged_status(
            "resolving terminal session owner failed",
            &error,
            Code::Internal,
            "terminal session owner could not be resolved",
            error_detail(ErrorReason::Unexpected),
        ),
        error => logged_status(
            "ensuring terminal session failed",
            &ErrorChain(&error),
            Code::Unavailable,
            "terminal session could not be started",
            error_detail(ErrorReason::TerminalUnavailable),
        ),
    }
}

fn start_scratch_terminal_session_status(
    remote_hosts: &RemoteHosts,
    error: StartScratchTerminalSessionError,
) -> Status {
    match error {
        StartScratchTerminalSessionError::UnknownHost(_) => invalid_argument("host"),
        StartScratchTerminalSessionError::HostUnavailable(unavailable) => {
            unavailable_hosts::refused(remote_hosts, *unavailable)
        }
        StartScratchTerminalSessionError::UnsupportedLifecycle => {
            Status::failed_precondition("named session creation requires a multiplexer lifecycle")
        }
        StartScratchTerminalSessionError::BaseOwned { .. } => {
            Status::failed_precondition(error.to_string())
        }
        StartScratchTerminalSessionError::DirectoryNotFound(ref directory) => Status::with_details(
            Code::FailedPrecondition,
            error.to_string(),
            ErrorDetail {
                path: Some(directory.to_string()),
                ..error_detail(ErrorReason::NotDirectory)
            }
            .encode_to_vec()
            .into(),
        ),
        StartScratchTerminalSessionError::HomeUnavailable => {
            Status::unavailable("the server's home directory is unavailable for new sessions")
        }
        StartScratchTerminalSessionError::Remote(RemoteScratchSessionError::Refused(reason)) => {
            Status::failed_precondition(reason)
        }
        StartScratchTerminalSessionError::Remote(RemoteScratchSessionError::Unsupported(
            reason,
        )) => Status::with_details(
            Code::FailedPrecondition,
            reason,
            error_detail(ErrorReason::HostMimuxUnsupported)
                .encode_to_vec()
                .into(),
        ),
        StartScratchTerminalSessionError::Remote(RemoteScratchSessionError::Unavailable(
            reason,
        )) => Status::with_details(
            Code::Unavailable,
            reason,
            error_detail(ErrorReason::TerminalUnavailable)
                .encode_to_vec()
                .into(),
        ),
        StartScratchTerminalSessionError::DirectoryUnreadable { .. } => logged_status(
            "reading a new session's directory failed",
            &error,
            Code::Internal,
            "the new session's directory could not be read",
            error_detail(ErrorReason::Unexpected),
        ),
        StartScratchTerminalSessionError::Unexpected(error) => logged_status(
            "reading projects for a scratch session failed",
            &error,
            Code::Internal,
            "the scratch session's name could not be chosen",
            error_detail(ErrorReason::Unexpected),
        ),
        error => logged_status(
            "starting a scratch terminal session failed",
            &error,
            Code::Unavailable,
            "the scratch session could not be started",
            error_detail(ErrorReason::TerminalUnavailable),
        ),
    }
}

fn resolve_terminal_path_status(error: &ResolveTerminalPathError) -> Status {
    match error {
        ResolveTerminalPathError::Unexpected(_) => logged_status(
            "reading the session's quick-read policy failed",
            error,
            Code::Internal,
            "the terminal path could not be resolved",
            error_detail(ErrorReason::Unexpected),
        ),
        ResolveTerminalPathError::Terminal(_) | ResolveTerminalPathError::Worker(_) => {
            logged_status(
                "inspecting the terminal's panes failed",
                error,
                Code::Unavailable,
                "the terminal's panes are unavailable",
                error_detail(ErrorReason::TerminalUnavailable),
            )
        }
    }
}

fn list_terminal_sessions_status(error: &ListTerminalSessionsError) -> Status {
    logged_status(
        "listing terminal sessions failed",
        error,
        Code::Unavailable,
        "terminal sessions are unavailable",
        error_detail(ErrorReason::TerminalUnavailable),
    )
}

fn check_terminal_session_status(error: &CheckTerminalSessionError) -> Status {
    logged_status(
        "checking terminal session failed",
        error,
        Code::Unavailable,
        "terminal session health is unavailable",
        error_detail(ErrorReason::TerminalUnavailable),
    )
}

fn wake_remote_host_status(error: WakeRemoteHostError) -> Status {
    let (message, reason) = match &error {
        WakeRemoteHostError::UnknownHost(_) => return invalid_argument("host"),
        WakeRemoteHostError::Send(_) => {
            return logged_status(
                "sending a wake packet failed",
                &format!("{:#}", anyhow::Error::from(error)),
                Code::Unavailable,
                "the wake packet could not be sent",
                ErrorDetail::default(),
            );
        }
        WakeRemoteHostError::NetworksUnreadable(_) => (
            "this machine cannot tell which network it is on",
            ErrorReason::WakeNetworkUnknown,
        ),
        WakeRemoteHostError::Refused { refusal, .. } => (
            match refusal {
                RemoteHostWakeRefusal::Unconfigured => {
                    "this machine's configuration gives the host no wake target"
                }
                RemoteHostWakeRefusal::OtherNetwork => {
                    "this machine is not on the host's home network"
                }
                RemoteHostWakeRefusal::NetworkUnknown => {
                    "this machine cannot tell which network it is on"
                }
            },
            ErrorReason::from(*refusal),
        ),
    };
    tracing::info!(
        error = format!("{:#}", anyhow::Error::from(error)),
        "refused to send a wake packet"
    );
    status(Code::FailedPrecondition, message, error_detail(reason))
}
