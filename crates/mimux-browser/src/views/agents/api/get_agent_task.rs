use mimux_client::{MimuxClient, request};
use mimux_models::agents::AgentTaskId;
use mimux_wire::pb;

use crate::shared::grpc::RequestError;

/// A linked task's status and Markdown body from the server's pwf.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::agents) struct AgentTaskDetails {
    pub(in crate::views::agents) title: String,
    pub(in crate::views::agents) status: String,
    pub(in crate::views::agents) body: String,
}

pub(in crate::views::agents) async fn get_agent_task(
    grpc_client: &MimuxClient,
    task: &AgentTaskId,
) -> Result<AgentTaskDetails, RequestError> {
    let response = grpc_client
        .agents()
        .get_agent_task(request(pb::GetAgentTaskRequest {
            task_id: task.to_string(),
        }))
        .await?
        .into_inner();
    Ok(AgentTaskDetails {
        title: response.title,
        status: response.status,
        body: response.body,
    })
}
