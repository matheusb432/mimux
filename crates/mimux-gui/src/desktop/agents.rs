//! The Agents panel's requests the desktop answers off its loop: answering an agent, which may
//! wait on another host over SSH, and reading a linked task from this machine's pwf.

use std::time::Duration;

use anyhow::Context as _;
use mimux_client::request;
use mimux_models::agents::AgentTaskId;
use mimux_wire::{agents::AgentAnswerRequest, pb};
use tokio::sync::mpsc;

use crate::{
    server_access::ServerAccess,
    window_shell::{
        ShellCommand,
        agents::{AgentOutcome, AgentReply, AgentRequestId, AgentTaskDetails},
    },
};

/// Bounds one request, which the server bounds again for another host's answer.
const AGENT_REQUEST_DURATION_MAX: Duration = Duration::from_secs(30);

/// Answers an agent and tells the window how that went.
pub(crate) async fn answer(
    access: ServerAccess,
    id: AgentRequestId,
    answer: AgentAnswerRequest,
    commands: mpsc::Sender<ShellCommand>,
) {
    let result = bounded(async {
        access
            .connect()
            .await?
            .agents()
            .answer_agent(request(pb::AnswerAgentRequest::from(&answer)))
            .await
            .map_err(mimux_client::RpcError::from)?;
        anyhow::Ok(AgentOutcome::Done)
    })
    .await;
    reply(&commands, id, result).await;
}

/// Reads a linked task and tells the window.
pub(crate) async fn task(
    access: ServerAccess,
    id: AgentRequestId,
    task: AgentTaskId,
    commands: mpsc::Sender<ShellCommand>,
) {
    let result = bounded(async {
        let response = access
            .connect()
            .await?
            .agents()
            .get_agent_task(request(pb::GetAgentTaskRequest {
                task_id: task.to_string(),
            }))
            .await
            .map_err(mimux_client::RpcError::from)?
            .into_inner();
        anyhow::Ok(AgentOutcome::Task(AgentTaskDetails {
            title: response.title,
            status: response.status,
            body: response.body,
            path: response.path.into(),
        }))
    })
    .await;
    reply(&commands, id, result).await;
}

async fn bounded(
    work: impl Future<Output = anyhow::Result<AgentOutcome>>,
) -> anyhow::Result<AgentOutcome> {
    tokio::time::timeout(AGENT_REQUEST_DURATION_MAX, work)
        .await
        .context("the server did not answer in time")?
}

async fn reply(
    commands: &mpsc::Sender<ShellCommand>,
    id: AgentRequestId,
    result: anyhow::Result<AgentOutcome>,
) {
    let outcome = result.unwrap_or_else(|error| AgentOutcome::Failed(format!("{error:#}")));
    let _ = commands
        .send(ShellCommand::Agent(AgentReply { id, outcome }))
        .await;
}
