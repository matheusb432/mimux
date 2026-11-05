use mimux_application::agents::{
    answer_agent::{self, AnswerAgent, AnswerAgentError},
    get_agent_task::{self, GetAgentTask, GetAgentTaskError},
    review_agent_thread::{AgentThreadReviewChoice, ReviewAgentThreadError},
};
use mimux_models::agents::{
    AGENT_CLOSED_THREADS_PAGE_MAX, AGENT_THREADS_CLOSED_SHOWN, AgentTaskId, AgentThreadKey,
};
use mimux_wire::{
    agents::{AgentAnswerRequest, AgentReportRequest, decode_page_token, decode_thread_key},
    pb::{self, ErrorReason, agent_service_server::AgentService},
};
use tonic::{Code, Request, Response, Status};

use crate::{
    agents::AgentReportError,
    grpc::{error_detail, invalid_argument, logged_status},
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
                AgentReportError::OtherTmuxServer => Status::failed_precondition(error.to_string()),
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

    async fn get_agent_task(
        &self,
        request: Request<pb::GetAgentTaskRequest>,
    ) -> Result<Response<pb::GetAgentTaskResponse>, Status> {
        let id = AgentTaskId::try_new(request.into_inner().task_id)
            .map_err(|_| invalid_argument("task_id"))?;
        let task = get_agent_task::execute(GetAgentTask { id }, self.state.agents.tasks())
            .await
            .map_err(|error| match error {
                GetAgentTaskError::NotFound => Status::not_found(error.to_string()),
                GetAgentTaskError::Unavailable(_) => logged_status(
                    "reading a pwf task failed",
                    &error,
                    Code::Unavailable,
                    "pwf is unavailable",
                    error_detail(ErrorReason::Unexpected),
                ),
            })?;
        Ok(Response::new(pb::GetAgentTaskResponse {
            title: task.title,
            status: task.status,
            body: task.body,
            path: task.path.to_string_lossy().into_owned(),
        }))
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
            0 => AGENT_THREADS_CLOSED_SHOWN,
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
}
