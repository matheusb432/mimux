use mimux_application::terminal::{
    check_remote_terminal_session::{self, CheckRemoteTerminalSession},
    check_terminal_session::{self, CheckTerminalSessionError, CheckTerminalSessionOk},
    delete_remote_terminal_session::{self, DeleteRemoteTerminalSessionError},
    delete_terminal_session::{self, DeleteTerminalSessionError},
    list_terminal_sessions::{self, ListTerminalSessionsError},
};
use mimux_models::{RemoteHost, RemoteHostListing, RemoteHostSessions, SessionName};
use mimux_wire::pb::{
    self, CheckTerminalSessionRequest, CheckTerminalSessionResponse, DeleteTerminalSessionRequest,
    DeleteTerminalSessionResponse, ErrorReason, ListTerminalSessionsRequest,
    ListTerminalSessionsResponse, terminal_session_service_server::TerminalSessionService,
};
use tonic::{Code, Request, Response, Status};

use crate::{
    grpc::{error_detail, invalid_argument, logged_status},
    state::{AppState, CommittedChange},
};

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
        delete_remote_terminal_session::execute(
            delete_remote_terminal_session::DeleteRemoteTerminalSession {
                host: host.clone(),
                session_name: session_name.clone(),
            },
            remote_hosts.configured(),
            &remote_hosts.client,
            &self.state.database,
        )
        .await
        .map_err(|error| match error {
            DeleteRemoteTerminalSessionError::UnknownHost(_) => invalid_argument("host"),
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
        })?;
        self.state
            .committed_changes
            .publish(CommittedChange::ProjectTerminalTabs);
        remote_hosts.record_deleted(&host, &session_name);
        remote_hosts.request_listing();
        Ok(Response::new(DeleteTerminalSessionResponse {}))
    }
}

#[tonic::async_trait]
impl TerminalSessionService for TerminalSessionApi {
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
        delete_terminal_session::execute(
            delete_terminal_session::DeleteTerminalSession {
                session_name: session_name.clone(),
            },
            self.state.terminal.clone(),
            &self.state.database,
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
                .map(encode_remote_host_sessions)
                .collect(),
        }))
    }
}

fn encode_remote_host_sessions(state: RemoteHostSessions) -> pb::RemoteHostSessions {
    use pb::remote_host_sessions::Listing;

    pb::RemoteHostSessions {
        host: state.host.to_string(),
        listing: match state.listing {
            RemoteHostListing::Pending => None,
            RemoteHostListing::Running(sessions) => {
                Some(Listing::Running(pb::RemoteSessionNames {
                    session_names: sessions.into_iter().map(String::from).collect(),
                }))
            }
            RemoteHostListing::Unreachable { reason } => Some(Listing::Unreachable(reason)),
        },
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
