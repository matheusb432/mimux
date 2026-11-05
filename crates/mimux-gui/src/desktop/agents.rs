//! The Agents panel's requests the desktop answers off its loop: answering an agent, which may
//! wait on another host over SSH, reading a linked task from this machine's pwf, and asking an
//! app to show one of its items.

use std::time::Duration;

use anyhow::Context as _;
use mimux_client::{RpcError, host_request, request};
use mimux_models::{
    agents::AgentTaskId,
    apps::{AppId, AppLink},
};
use mimux_wire::{
    agents::AgentAnswerRequest,
    pb::{self, ErrorReason},
};
use tokio::sync::mpsc;
use tonic::Code;

use crate::{
    server_access::ServerAccess,
    window_shell::{
        ShellCommand,
        agents::{
            AgentOutcome, AgentReply, AgentRequestId, AgentTaskDetails, app_items::AppRevealFailure,
        },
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
            .answer_agent(host_request(pb::AnswerAgentRequest::from(&answer)))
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

/// Asks the server to have the app show `link` in its own window, and tells the window, which
/// says on the item's row why when the app did not.
pub(crate) async fn reveal(
    access: ServerAccess,
    id: AgentRequestId,
    app: AppId,
    link: AppLink,
    commands: mpsc::Sender<ShellCommand>,
) {
    let asked = tokio::time::timeout(AGENT_REQUEST_DURATION_MAX, async {
        let client = access.connect().await.map_err(|error| {
            tracing::debug!(%error, "connecting to reveal an app's item failed");
            AppRevealFailure::ServerUnanswered
        })?;
        let answer = client
            .apps()
            .reveal_app(request(pb::RevealAppRequest {
                app_id: app.to_string(),
                link: link.to_string(),
            }))
            .await;
        answer.map(drop).map_err(|status| {
            let error = RpcError::from(status);
            let failure = reveal_failure(error.code(), error.reason());
            if failure == AppRevealFailure::Unexpected {
                tracing::warn!(%app, %error, "revealing an app's item failed");
            }
            failure
        })
    })
    .await;
    let outcome = match asked {
        Ok(Ok(())) => AgentOutcome::Done,
        Ok(Err(failure)) => AgentOutcome::RevealFailed(failure),
        Err(_) => AgentOutcome::RevealFailed(AppRevealFailure::ServerUnanswered),
    };
    let _ = commands
        .send(ShellCommand::Agent(AgentReply { id, outcome }))
        .await;
}

/// Why `RevealApp` failed, from its status: the app's own answer when the server names one.
fn reveal_failure(code: Code, reason: Option<ErrorReason>) -> AppRevealFailure {
    match (code, reason) {
        (_, Some(ErrorReason::AppNotFound)) => AppRevealFailure::AppNotConfigured,
        (_, Some(ErrorReason::AppStopped)) => AppRevealFailure::AppStopped,
        (_, Some(ErrorReason::AppUnreachable)) => AppRevealFailure::AppUnreachable,
        (_, Some(ErrorReason::AppLinkNotFound)) => AppRevealFailure::LinkGone,
        (_, Some(ErrorReason::AppWindowUnavailable)) => AppRevealFailure::WindowUnavailable,
        // A server without the RPC is a build older than this window.
        (Code::Unimplemented, _) => AppRevealFailure::ServerOutdated,
        (Code::Unavailable | Code::DeadlineExceeded | Code::Cancelled, _) => {
            AppRevealFailure::ServerUnanswered
        }
        _ => AppRevealFailure::Unexpected,
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reveal_failures_say_what_the_server_or_the_app_answered() {
        let cases = [
            (Code::Unimplemented, None, AppRevealFailure::ServerOutdated),
            (
                Code::NotFound,
                Some(ErrorReason::AppLinkNotFound),
                AppRevealFailure::LinkGone,
            ),
            (
                Code::Unavailable,
                Some(ErrorReason::AppWindowUnavailable),
                AppRevealFailure::WindowUnavailable,
            ),
            (
                Code::Unavailable,
                Some(ErrorReason::AppStopped),
                AppRevealFailure::AppStopped,
            ),
            (
                Code::Unavailable,
                Some(ErrorReason::AppUnreachable),
                AppRevealFailure::AppUnreachable,
            ),
            (
                Code::NotFound,
                Some(ErrorReason::AppNotFound),
                AppRevealFailure::AppNotConfigured,
            ),
            (
                Code::DeadlineExceeded,
                None,
                AppRevealFailure::ServerUnanswered,
            ),
            (Code::Unavailable, None, AppRevealFailure::ServerUnanswered),
            (Code::Internal, None, AppRevealFailure::Unexpected),
        ];
        for (code, reason, expected) in cases {
            assert_eq!(
                reveal_failure(code, reason),
                expected,
                "{code:?} {reason:?}"
            );
        }
    }
}
