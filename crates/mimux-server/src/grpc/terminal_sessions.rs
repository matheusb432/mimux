use mimux_application::terminal::{
    check_terminal_session::{self, CheckTerminalSessionError, CheckTerminalSessionOk},
    delete_terminal_session::{self, DeleteTerminalSessionError},
    list_terminal_sessions::{self, ListTerminalSessionsError},
};
use mimux_models::SessionName;
use mimux_wire::pb::{
    CheckTerminalSessionRequest, CheckTerminalSessionResponse, DeleteTerminalSessionRequest,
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

#[tonic::async_trait]
impl TerminalSessionService for TerminalSessionApi {
    async fn delete_terminal_session(
        &self,
        request: Request<DeleteTerminalSessionRequest>,
    ) -> Result<Response<DeleteTerminalSessionResponse>, Status> {
        let session_name = SessionName::try_new(request.into_inner().session_name)
            .map_err(|_| invalid_argument("session_name"))?;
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
            .publish(CommittedChange::ProjectCatalog);
        self.state.recent_file_sessions.remove(&session_name);
        Ok(Response::new(DeleteTerminalSessionResponse {}))
    }

    async fn check_terminal_session(
        &self,
        request: Request<CheckTerminalSessionRequest>,
    ) -> Result<Response<CheckTerminalSessionResponse>, Status> {
        let session_name = SessionName::try_new(request.into_inner().session_name)
            .map_err(|_| invalid_argument("session_name"))?;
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
        Ok(Response::new(ListTerminalSessionsResponse {
            session_names: session_names.into_iter().map(String::from).collect(),
        }))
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
