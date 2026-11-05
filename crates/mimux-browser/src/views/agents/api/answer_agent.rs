use mimux_client::{MimuxClient, RpcError, host_request};
use mimux_wire::{agents::AgentAnswerRequest, pb};
use tonic::Code;

use crate::shared::grpc::RequestError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::agents) enum AnswerAgentError {
    /// The agent moved on from what the answer was for.
    Refused,
    /// The agent is no longer running.
    Gone,
    Request(RequestError),
}

pub(in crate::views::agents) async fn answer_agent(
    grpc_client: &MimuxClient,
    answer: &AgentAnswerRequest,
) -> Result<(), AnswerAgentError> {
    grpc_client
        .agents()
        .answer_agent(host_request(pb::AnswerAgentRequest::from(answer)))
        .await
        .map_err(|status| {
            let error = RpcError::from_status(&status);
            match (error.code(), error.detail()) {
                (Code::FailedPrecondition, None) => AnswerAgentError::Refused,
                (Code::NotFound, None) => AnswerAgentError::Gone,
                _ => AnswerAgentError::Request(error.into()),
            }
        })?;
    Ok(())
}
