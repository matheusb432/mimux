//! The Agents panel's requests the desktop answers off its loop: answering an agent, which may
//! wait on another host over SSH, closing, reopening, and resuming threads, and asking an app to
//! show one of its items.

use std::time::Duration;

use anyhow::Context as _;
use mimux_client::{RpcError, host_request, request};
use mimux_models::{
    RemoteHostSessions, SessionName,
    agents::{AgentResumedSession, AgentThreadKey},
    apps::{AppId, AppLink},
};
use mimux_wire::{
    agents::{AgentAnswerRequest, AgentResumeRequest},
    pb::{self, ErrorReason},
};
use tokio::sync::{mpsc, watch};
use tonic::Code;

use crate::{
    server_access::ServerAccess,
    window_shell::{
        ShellCommand,
        agents::{AgentOutcome, AgentReply, AgentRequestId, app_items::AppRevealFailure},
    },
};

/// Bounds one request, which the server bounds again for another host's answer.
const AGENT_REQUEST_DURATION_MAX: Duration = Duration::from_secs(30);
/// Bounds the wait for another host's listing to show the session a thread resumed in, which
/// its tab needs before it opens.
const RESUMED_LISTING_WAIT_MAX: Duration = Duration::from_secs(5);

/// A review this host writes of a thread.
pub(crate) enum Review {
    Close(AgentThreadKey),
    Reopen(AgentThreadKey),
}

/// Closes or reopens a thread with this host's review and tells the window how that went.
pub(crate) async fn review(
    access: ServerAccess,
    id: AgentRequestId,
    review: Review,
    commands: mpsc::Sender<ShellCommand>,
) {
    let result = bounded(async {
        let client = access.connect().await?;
        let mut agents = client.agents();
        match &review {
            Review::Close(thread) => agents
                .close_agent_thread(request(pb::CloseAgentThreadRequest {
                    thread: Some(thread.into()),
                }))
                .await
                .map(drop),
            Review::Reopen(thread) => agents
                .reopen_agent_thread(request(pb::ReopenAgentThreadRequest {
                    thread: Some(thread.into()),
                }))
                .await
                .map(drop),
        }
        .map_err(RpcError::from)?;
        anyhow::Ok(AgentOutcome::Done)
    })
    .await;
    reply(&commands, id, result).await;
}

/// Resumes a thread on the host that owns it and tells the window the session it resumed in,
/// once another host's listing shows that session, so its tab can open.
pub(crate) async fn resume(
    access: ServerAccess,
    id: AgentRequestId,
    resume: AgentResumeRequest,
    commands: mpsc::Sender<ShellCommand>,
) {
    let result = bounded(async {
        let client = access.connect().await?;
        let response = client
            .agents()
            .resume_agent_thread(host_request(pb::ResumeAgentThreadRequest::from(&resume)))
            .await
            .map_err(RpcError::from)?
            .into_inner();
        let resumed = AgentResumedSession::try_from(response)
            .context("the server named the resumed session in a form this window can't read")?;
        if let Some(host) = &resume.host {
            let listings = access.link().remote_hosts();
            // Without a refresh, the host's next periodic listing may still show the session
            // within the wait.
            if let Err(status) = client
                .terminal_sessions()
                .refresh_remote_hosts(request(pb::RefreshRemoteHostsRequest {}))
                .await
            {
                tracing::debug!(%host, error = %RpcError::from(status), "refreshing hosts after a resume failed");
            }
            wait_for_listing(listings, host, &resumed.session).await;
        }
        anyhow::Ok(AgentOutcome::Resumed(resumed))
    })
    .await;
    reply(&commands, id, result).await;
}

/// Waits, at most [`RESUMED_LISTING_WAIT_MAX`], until `host`'s listing shows `session`.
async fn wait_for_listing(
    mut listings: watch::Receiver<Vec<RemoteHostSessions>>,
    host: &mimux_models::RemoteHost,
    session: &SessionName,
) {
    let listed = listings.wait_for(|hosts| {
        hosts
            .iter()
            .any(|state| state.host == *host && state.listing.runs(session))
    });
    let _ = tokio::time::timeout(RESUMED_LISTING_WAIT_MAX, listed).await;
}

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
