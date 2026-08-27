use mimux_application::terminal::check_terminal_session::{
    self, CheckTerminalSessionError, CheckTerminalSessionOk,
};
use mimux_models::SessionName;
use mimux_wire::v1::{
    CheckTerminalSessionRequest, CheckTerminalSessionResponse, ErrorReason,
    terminal_session_service_server::TerminalSessionService,
};
use tonic::{Code, Request, Response, Status};

use crate::{
    grpc::{error_detail, invalid_argument, logged_status},
    state::AppState,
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
    async fn check_terminal_session(
        &self,
        request: Request<CheckTerminalSessionRequest>,
    ) -> Result<Response<CheckTerminalSessionResponse>, Status> {
        let session_name = SessionName::try_new(request.into_inner().session_name)
            .map_err(|_| invalid_argument("session_name"))?;
        let terminal = self.state.terminal.clone();
        let result = tokio::task::spawn_blocking(move || {
            check_terminal_session::execute(
                check_terminal_session::CheckTerminalSession { session_name },
                terminal.as_ref(),
            )
        })
        .await
        .map_err(|error| check_terminal_session_task_status(&error))?
        .map_err(|error| check_terminal_session_status(&error))?;
        Ok(Response::new(CheckTerminalSessionResponse {
            live: matches!(result, CheckTerminalSessionOk::Live),
        }))
    }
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

fn check_terminal_session_task_status(error: &tokio::task::JoinError) -> Status {
    logged_status(
        "terminal session check worker failed",
        error,
        Code::Unavailable,
        "terminal session health is unavailable",
        error_detail(ErrorReason::TerminalUnavailable),
    )
}
