use mimux_client::{MimuxClient, RpcError, host_request, request};
use mimux_models::agents::{AgentResumedSession, AgentThreadKey};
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
