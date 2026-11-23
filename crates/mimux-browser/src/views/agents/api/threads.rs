use mimux_client::{MimuxClient, RpcError, host_request, request};
use mimux_models::agents::{
    AGENT_CLOSED_THREADS_PAGE_DEFAULT, AgentClosedThreadsPage, AgentResumedSession, AgentThreadKey,
    AgentThreadListing,
};
use mimux_wire::{agents::AgentResumeRequest, pb};
use tonic::Code;

use super::super::agent_threads::ThreadReviewChoice;
use crate::shared::grpc::RequestError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::agents) enum ThreadRequestError {
    Missing,
    Refused,
    Request(RequestError),
}

impl From<tonic::Status> for ThreadRequestError {
    fn from(status: tonic::Status) -> Self {
        let error = RpcError::from_status(&status);
        match (error.code(), error.detail()) {
            (Code::NotFound, None) => Self::Missing,
            (Code::FailedPrecondition, None) => Self::Refused,
            _ => Self::Request(error.into()),
        }
    }
}

pub(in crate::views::agents) async fn review_thread(
    client: &MimuxClient,
    thread: &AgentThreadKey,
    choice: ThreadReviewChoice,
) -> Result<(), ThreadRequestError> {
    match choice {
        ThreadReviewChoice::Close { .. } => client
            .agents()
            .close_agent_thread(request(pb::CloseAgentThreadRequest {
                thread: Some(thread.into()),
            }))
            .await
            .map(drop),
        ThreadReviewChoice::Reopen => client
            .agents()
            .reopen_agent_thread(request(pb::ReopenAgentThreadRequest {
                thread: Some(thread.into()),
            }))
            .await
            .map(drop),
    }
    .map_err(Into::into)
}

/// A page of the closed threads a search found, and the token of the page after it.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::views::agents) struct ClosedThreadsFound {
    pub(in crate::views::agents) listings: Vec<AgentThreadListing>,
    pub(in crate::views::agents) next_page_token: Option<String>,
}

pub(in crate::views::agents) async fn search_closed_threads(
    client: &MimuxClient,
    query: String,
    page_token: Option<String>,
) -> Result<ClosedThreadsFound, RequestError> {
    let response = client
        .agents()
        .list_closed_agent_threads(request(pb::ListClosedAgentThreadsRequest {
            // A default page is far below `u32::MAX`.
            page_size: u32::try_from(AGENT_CLOSED_THREADS_PAGE_DEFAULT).unwrap_or(u32::MAX),
            page_token,
            query: Some(query),
        }))
        .await
        .map_err(|status| RequestError::from(RpcError::from_status(&status)))?
        .into_inner();
    let next_page_token = Some(response.next_page_token.clone()).filter(|token| !token.is_empty());
    let page =
        AgentClosedThreadsPage::try_from(response).map_err(|_| RequestError::InvalidResponse)?;
    Ok(ClosedThreadsFound {
        listings: page.threads,
        next_page_token,
    })
}

pub(in crate::views::agents) async fn resume_thread(
    client: &MimuxClient,
    resume: &AgentResumeRequest,
) -> Result<AgentResumedSession, ThreadRequestError> {
    let response = client
        .agents()
        .resume_agent_thread(host_request(pb::ResumeAgentThreadRequest::from(resume)))
        .await?;
    AgentResumedSession::try_from(response.into_inner())
        .map_err(|_| ThreadRequestError::Request(RequestError::InvalidResponse))
}
