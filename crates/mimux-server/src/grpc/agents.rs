use mimux_application::agents::{
    answer_agent::{self, AnswerAgent, AnswerAgentError},
    get_agent_transcript::{self, GetAgentTranscript, GetAgentTranscriptError},
    list_agent_transcripts::{self, ListAgentTranscripts, ListAgentTranscriptsError},
    resume_agent_thread::{self, ResumeAgentThread, ResumeAgentThreadError},
    review_agent_thread::{AgentThreadReviewChoice, ReviewAgentThreadError},
    search_agent_transcripts::{self, SearchAgentTranscripts, SearchAgentTranscriptsError},
    transcript_query::TranscriptFilterError,
};
use mimux_models::agents::{
    AGENT_CLOSED_THREADS_PAGE_DEFAULT, AGENT_CLOSED_THREADS_PAGE_MAX, AgentThreadKey,
    AgentThreadSearch,
    transcripts::{
        TRANSCRIPT_SEARCH_HITS_PAGE_DEFAULT, TRANSCRIPT_SEARCH_HITS_PAGE_MAX,
        TRANSCRIPT_SESSIONS_PAGE_DEFAULT, TRANSCRIPT_SESSIONS_PAGE_MAX,
        TRANSCRIPT_TEXT_CHARS_SHOWN_DEFAULT, TRANSCRIPT_TURNS_SHOWN_DEFAULT, TranscriptIndexed,
        TranscriptSessionIdPrefix, TranscriptTurnIndex,
    },
};
use mimux_wire::{
    agents::{
        AgentAnswerRequest, AgentReportRequest, AgentResumeRequest, decode_page_token,
        decode_thread_key, decode_transcript_filter, decode_transcript_page_token,
        decode_transcript_text_scope,
    },
    host_forward::HostForwardMethod,
    pb::{self, ErrorReason, agent_service_server::AgentService},
};
use prost::Message as _;
use tonic::{Code, Request, Response, Status};

use crate::{
    agent_transcripts::AgentTranscripts,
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

impl AgentApi {
    fn transcripts(&self) -> Result<&AgentTranscripts, Status> {
        self.state.agent_transcripts.as_ref().ok_or_else(|| {
            Status::with_details(
                Code::Unavailable,
                "the agent transcript index is unavailable",
                error_detail(ErrorReason::Unexpected).encode_to_vec().into(),
            )
        })
    }
}

/// A page size within `1..=max`, where zero asks for `default`.
fn page_size(requested: u32, default: usize, max: usize) -> usize {
    match requested {
        0 => default,
        size => usize::try_from(size).unwrap_or(max).min(max),
    }
}

/// An invalid request whose message names what is wrong with it.
fn invalid_request_described(error: &impl std::fmt::Display) -> Status {
    Status::with_details(
        Code::InvalidArgument,
        error.to_string(),
        error_detail(ErrorReason::InvalidArgument)
            .encode_to_vec()
            .into(),
    )
}

fn transcript_index_failed(error: &anyhow::Error) -> Status {
    logged_status(
        "reading the agent transcript index failed",
        &format!("{error:#}"),
        Code::Unavailable,
        "the agent transcript index cannot be read",
        error_detail(ErrorReason::Unexpected),
    )
}

fn transcript_filter_status(error: &TranscriptFilterError) -> Status {
    invalid_request_described(error)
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
            | AnswerAgentError::RemoteDialogOpen(_) => Status::with_details(
                Code::FailedPrecondition,
                error.to_string(),
                error_detail(ErrorReason::AgentDialogOpen)
                    .encode_to_vec()
                    .into(),
            ),
            AnswerAgentError::DialogNotShown | AnswerAgentError::RemoteDialogNotShown(_) => {
                Status::with_details(
                    Code::FailedPrecondition,
                    error.to_string(),
                    error_detail(ErrorReason::AgentDialogNotShown)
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
        let search = AgentThreadSearch::parse(request.query.as_deref().unwrap_or_default())
            .map_err(|error| invalid_request_described(&error))?;
        let limit = match request.page_size {
            0 => AGENT_CLOSED_THREADS_PAGE_DEFAULT,
            size => usize::try_from(size)
                .unwrap_or(AGENT_CLOSED_THREADS_PAGE_MAX)
                .min(AGENT_CLOSED_THREADS_PAGE_MAX),
        };
        let page = self
            .state
            .agents
            .closed_threads(search, after, limit)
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

    async fn list_agent_transcripts(
        &self,
        request: Request<pb::ListAgentTranscriptsRequest>,
    ) -> Result<Response<pb::ListAgentTranscriptsResponse>, Status> {
        let request = request.into_inner();
        let transcripts = self.transcripts()?;
        let filter = decode_transcript_filter(request.filter)
            .map_err(|error| invalid_argument(error.field()))?;
        let page_token = decode_transcript_page_token(request.page_token)
            .map_err(|error| invalid_argument(error.field()))?;
        let backlog = transcripts.catch_up().await;
        let page = list_agent_transcripts::execute(
            ListAgentTranscripts {
                filter,
                page_size: page_size(
                    request.page_size,
                    TRANSCRIPT_SESSIONS_PAGE_DEFAULT,
                    TRANSCRIPT_SESSIONS_PAGE_MAX,
                ),
                page_token,
                now: jiff::Zoned::now(),
            },
            transcripts.index(),
            &self.state.db,
        )
        .await
        .map_err(|error| list_agent_transcripts_status(&error))?;
        Ok(Response::new(
            (&TranscriptIndexed {
                value: page,
                backlog,
            })
                .into(),
        ))
    }

    async fn search_agent_transcripts(
        &self,
        request: Request<pb::SearchAgentTranscriptsRequest>,
    ) -> Result<Response<pb::SearchAgentTranscriptsResponse>, Status> {
        let request = request.into_inner();
        let transcripts = self.transcripts()?;
        let filter = decode_transcript_filter(request.filter)
            .map_err(|error| invalid_argument(error.field()))?;
        let page_token = decode_transcript_page_token(request.page_token)
            .map_err(|error| invalid_argument(error.field()))?;
        let backlog = transcripts.catch_up().await;
        let page = search_agent_transcripts::execute(
            SearchAgentTranscripts {
                filter,
                query: request.query,
                scope: decode_transcript_text_scope(request.scope),
                page_size: page_size(
                    request.page_size,
                    TRANSCRIPT_SEARCH_HITS_PAGE_DEFAULT,
                    TRANSCRIPT_SEARCH_HITS_PAGE_MAX,
                ),
                page_token,
                now: jiff::Zoned::now(),
            },
            transcripts.index(),
            &self.state.db,
        )
        .await
        .map_err(|error| search_agent_transcripts_status(&error))?;
        Ok(Response::new(
            (&TranscriptIndexed {
                value: page,
                backlog,
            })
                .into(),
        ))
    }

    async fn get_agent_transcript(
        &self,
        request: Request<pb::GetAgentTranscriptRequest>,
    ) -> Result<Response<pb::GetAgentTranscriptResponse>, Status> {
        let request = request.into_inner();
        let transcripts = self.transcripts()?;
        let id = TranscriptSessionIdPrefix::try_new(request.session_id)
            .map_err(|error| invalid_request_described(&error))?;
        let backlog = transcripts.catch_up().await;
        let detail = get_agent_transcript::execute(
            GetAgentTranscript {
                id,
                turns_from: TranscriptTurnIndex::new(request.turns_from),
                turns_max: match request.turns_max {
                    0 => TRANSCRIPT_TURNS_SHOWN_DEFAULT,
                    turns => turns,
                },
                text_chars_max: match request.text_chars_max {
                    0 => TRANSCRIPT_TEXT_CHARS_SHOWN_DEFAULT,
                    chars => chars,
                },
            },
            transcripts.index(),
            &self.state.db,
        )
        .await
        .map_err(|error| get_agent_transcript_status(&error))?;
        Ok(Response::new(
            (&TranscriptIndexed {
                value: detail,
                backlog,
            })
                .into(),
        ))
    }
}

fn list_agent_transcripts_status(error: &ListAgentTranscriptsError) -> Status {
    match error {
        ListAgentTranscriptsError::Filter(error) => transcript_filter_status(error),
        ListAgentTranscriptsError::PageToken(error) => invalid_request_described(error),
        ListAgentTranscriptsError::Unexpected(error) => transcript_index_failed(error),
    }
}

fn search_agent_transcripts_status(error: &SearchAgentTranscriptsError) -> Status {
    match error {
        SearchAgentTranscriptsError::Query(error) => invalid_request_described(error),
        SearchAgentTranscriptsError::Filter(error) => transcript_filter_status(error),
        SearchAgentTranscriptsError::PageToken(error) => invalid_request_described(error),
        SearchAgentTranscriptsError::Unexpected(error) => transcript_index_failed(error),
    }
}

fn get_agent_transcript_status(error: &GetAgentTranscriptError) -> Status {
    match error {
        GetAgentTranscriptError::NotFound(_) => Status::with_details(
            Code::NotFound,
            error.to_string(),
            error_detail(ErrorReason::NotFound).encode_to_vec().into(),
        ),
        GetAgentTranscriptError::Ambiguous { .. } => invalid_request_described(error),
        GetAgentTranscriptError::Unexpected(error) => transcript_index_failed(error),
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
