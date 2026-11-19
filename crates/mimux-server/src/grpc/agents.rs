use mimux_application::agents::{
    answer_agent::{self, AnswerAgent, AnswerAgentError},
    resume_agent_thread::{self, ResumeAgentThread, ResumeAgentThreadError},
    review_agent_thread::{AgentThreadReviewChoice, ReviewAgentThreadError},
};
use mimux_models::agents::{
    AGENT_CLOSED_THREADS_PAGE_DEFAULT, AGENT_CLOSED_THREADS_PAGE_MAX, AgentThreadKey,
};
use mimux_wire::{
    agents::{
        AgentAnswerRequest, AgentReportRequest, AgentResumeRequest, decode_page_token,
        decode_thread_key,
    },
    host_forward::HostForwardMethod,
    pb::{self, ErrorReason, agent_service_server::AgentService},
};
use prost::Message as _;
use tonic::{Code, Request, Response, Status};

use crate::{
    agents::AgentReportError,
    grpc::{error_detail, host_forward, invalid_argument, logged_status},
    state::AppState,
};

#[derive(Clone)]
pub(super) struct AgentApi {
    state: AppState,
}

impl AgentApi {
    pub(super) const fn new(state: AppState) -> Self {
        Self { state }
    }

    async fn review(
        &self,
        thread: Option<pb::AgentThreadKey>,
        choice: AgentThreadReviewChoice,
    ) -> Result<(), Status> {
        let thread: AgentThreadKey =
            decode_thread_key(thread).map_err(|error| invalid_argument(error.field()))?;
        self.state
            .agents
            .review_thread(thread, choice)
            .await
            .map_err(|error| match error {
                ReviewAgentThreadError::NotFound => Status::not_found(error.to_string()),
                ReviewAgentThreadError::Unexpected(_) => logged_status(
                    "reviewing an agent thread failed",
                    &error,
                    Code::Unavailable,
                    "reviewing the agent thread failed",
                    error_detail(ErrorReason::Unexpected),
                ),
            })
    }
}

#[tonic::async_trait]
impl AgentService for AgentApi {
    async fn report_agent_event(
        &self,
        request: Request<pb::ReportAgentEventRequest>,
    ) -> Result<Response<pb::ReportAgentEventResponse>, Status> {
        let request = AgentReportRequest::try_from(request.into_inner())
            .map_err(|error| invalid_argument(error.field()))?;
        self.state
            .agents
            .report(request)
            .await
            .map_err(|error| match error {
                AgentReportError::OtherServer => Status::failed_precondition(error.to_string()),
                AgentReportError::Unsupported => Status::unimplemented(error.to_string()),
            })?;
        Ok(Response::new(pb::ReportAgentEventResponse {}))
    }

    async fn answer_agent(
        &self,
        request: Request<pb::AnswerAgentRequest>,
    ) -> Result<Response<pb::AnswerAgentResponse>, Status> {
        let request = AgentAnswerRequest::try_from(request.into_inner())
            .map_err(|error| invalid_argument(error.field()))?;
        let agents = &self.state.agents;
        // Another host admits its own answers, so a relay waits on nothing here.
        let _admission = match request.host {
            None => Some(agents.admit_answer().await),
            Some(_) => None,
        };
        answer_agent::execute(
            AnswerAgent {
                host: request.host,
                thread: request.thread,
                revision: request.revision,
                answer: request.answer,
            },
            self.state.remote_hosts.configured(),
            agents,
            &agents.terminal(),
            &self.state.remote_hosts.client,
        )
        .await
        .map_err(|error| match error {
            AnswerAgentError::UnknownHost(_) => invalid_argument("host"),
            AnswerAgentError::NotFound => Status::not_found(error.to_string()),
            AnswerAgentError::Refused(reason) => Status::failed_precondition(reason),
            AnswerAgentError::Unreachable(reason) => Status::unavailable(reason),
            AnswerAgentError::DialogStillOpen
            | AnswerAgentError::AlreadyTyped
            | AnswerAgentError::RemoteDialogOpen(_) => {
                Status::with_details(
                    Code::FailedPrecondition,
                    error.to_string(),
                    error_detail(ErrorReason::AgentDialogOpen)
                        .encode_to_vec()
                        .into(),
                )
            }
            AnswerAgentError::Failed(_) => logged_status(
                "answering an agent failed",
                &error,
                Code::Unavailable,
                "answering the agent failed",
                error_detail(ErrorReason::TerminalUnavailable),
            ),
        })?;
        Ok(Response::new(pb::AnswerAgentResponse {}))
    }

    async fn close_agent_thread(
        &self,
        request: Request<pb::CloseAgentThreadRequest>,
    ) -> Result<Response<pb::CloseAgentThreadResponse>, Status> {
        self.review(request.into_inner().thread, AgentThreadReviewChoice::Close)
            .await?;
        Ok(Response::new(pb::CloseAgentThreadResponse {}))
    }

    async fn reopen_agent_thread(
        &self,
        request: Request<pb::ReopenAgentThreadRequest>,
    ) -> Result<Response<pb::ReopenAgentThreadResponse>, Status> {
        self.review(request.into_inner().thread, AgentThreadReviewChoice::Reopen)
            .await?;
        Ok(Response::new(pb::ReopenAgentThreadResponse {}))
    }

    async fn sync_agent_hosts(
        &self,
        _request: Request<pb::SyncAgentHostsRequest>,
    ) -> Result<Response<pb::SyncAgentHostsResponse>, Status> {
        self.state.agents.request_sync();
        Ok(Response::new(pb::SyncAgentHostsResponse {}))
    }

    async fn list_closed_agent_threads(
        &self,
        request: Request<pb::ListClosedAgentThreadsRequest>,
    ) -> Result<Response<pb::ListClosedAgentThreadsResponse>, Status> {
        let request = request.into_inner();
        let after = request
            .page_token
            .filter(|token| !token.is_empty())
            .map(|token| decode_page_token(&token))
            .transpose()
            .map_err(|error| invalid_argument(error.field()))?;
        let limit = match request.page_size {
            0 => AGENT_CLOSED_THREADS_PAGE_DEFAULT,
            size => usize::try_from(size)
                .unwrap_or(AGENT_CLOSED_THREADS_PAGE_MAX)
                .min(AGENT_CLOSED_THREADS_PAGE_MAX),
        };
        let page = self
            .state
            .agents
            .closed_threads(after, limit)
            .await
            .map_err(|error| {
                logged_status(
                    "listing closed agent threads failed",
                    &format!("{error:#}"),
                    Code::Unavailable,
                    "closed agent threads cannot be read",
                    error_detail(ErrorReason::Unexpected),
                )
            })?;
        Ok(Response::new((&page).into()))
    }

    async fn resume_agent_thread(
        &self,
        request: Request<pb::ResumeAgentThreadRequest>,
    ) -> Result<Response<pb::ResumeAgentThreadResponse>, Status> {
        let mut request = request.into_inner();
        if let Some(host) = request.host.take() {
            let host =
                mimux_models::RemoteHost::try_new(host).map_err(|_| invalid_argument("host"))?;
            return host_forward::forward(
                &self.state,
                &host,
                HostForwardMethod::ResumeAgentThread,
                &request,
            )
            .await
            .map(Response::new);
        }
        let request = AgentResumeRequest::try_from(request)
            .map_err(|error| invalid_argument(error.field()))?;
        let agents = &self.state.agents;
        let host = agents
            .host()
            .cloned()
            .ok_or_else(|| Status::not_found(ResumeAgentThreadError::NotFound.to_string()))?;
        let resumed = resume_agent_thread::execute(
            ResumeAgentThread {
                host,
                thread: request.thread,
            },
            &self.state.db,
            &self.state.active_terminal_shell_lifecycle,
            self.state.terminal.clone(),
            &self.state.file_system,
            agents,
            &agents.terminal(),
        )
        .await
        .map_err(|error| resume_agent_thread_status(&error))?;
        Ok(Response::new((&resumed).into()))
    }
}

fn resume_agent_thread_status(error: &ResumeAgentThreadError) -> Status {
    match error {
        ResumeAgentThreadError::NotFound => Status::not_found(error.to_string()),
        ResumeAgentThreadError::OwnedElsewhere(_)
        | ResumeAgentThreadError::Live
        | ResumeAgentThreadError::NoWorkingDirectory
        | ResumeAgentThreadError::DirectoryGone(_)
        | ResumeAgentThreadError::UnsupportedLifecycle => {
            Status::failed_precondition(error.to_string())
        }
        ResumeAgentThreadError::NamesTaken => Status::aborted(error.to_string()),
        ResumeAgentThreadError::Unexpected(_) => logged_status(
            "reading an agent thread to resume failed",
            error,
            Code::Internal,
            "the agent thread could not be read",
            error_detail(ErrorReason::Unexpected),
        ),
        ResumeAgentThreadError::Terminal(_)
        | ResumeAgentThreadError::Worker(_)
        | ResumeAgentThreadError::Typing { .. } => logged_status(
            "resuming an agent thread failed",
            error,
            Code::Unavailable,
            "the agent thread could not be resumed",
            error_detail(ErrorReason::TerminalUnavailable),
        ),
    }
}
