//! The Agents panel's and the inbox's requests the desktop and the quake answer off their loops:
//! answering an agent, which may wait on another host over SSH, closing, reopening, and resuming
//! threads, asking an app to show one of its items, and reading the last lines of an agent's
//! pane.

use std::time::Duration;

use anyhow::Context as _;
use mimux_client::{RpcError, host_request, request};
use mimux_models::{
    HostSession, RemoteHostSessions, SessionName,
    agents::{
        AGENT_CLOSED_THREADS_PAGE_DEFAULT, AgentClosedThreadsPage, AgentResumedSession,
        AgentThreadKey,
    },
    apps::{AppActivationToken, AppId, AppLink},
    terminal_activity::TerminalPaneId,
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
        agents::{
            AgentOutcome, AgentReply, AgentRequest, AgentRequestId, AgentRequestKind,
            BranchPushResult, BranchPushStatus, PushAllResults, app_items::AppRevealFailure,
        },
    },
};

/// Bounds one request, which the server bounds again for another host's answer.
const AGENT_REQUEST_DURATION_MAX: Duration = Duration::from_secs(30);
/// Bounds the wait for another host's listing to show the session a thread resumed in, which
/// its tab needs before it opens.
const RESUMED_LISTING_WAIT_MAX: Duration = Duration::from_secs(5);

/// How many of a pane's last lines a peek reads.
const PEEK_LINE_COUNT: u32 = 12;

/// Answers `request` in the background, since an answer or a resume may wait on another host;
/// returns an Open's session instead, which the caller's window opens as it keeps sessions.
pub(crate) fn answer_off_loop(
    access: &ServerAccess,
    request: AgentRequest,
    commands: &mpsc::Sender<ShellCommand>,
) -> Option<(AgentRequestId, HostSession)> {
    let (access, id, commands) = (access.clone(), request.id, commands.clone());
    match request.kind {
        AgentRequestKind::Open(session) => return Some((id, session)),
        AgentRequestKind::Answer(request) => {
            tokio::spawn(answer(access, id, request, commands));
        }
        AgentRequestKind::Reveal {
            app,
            link,
            activation_token,
        } => {
            tokio::spawn(reveal(access, id, app, link, activation_token, commands));
        }
        AgentRequestKind::Close(thread) => {
            tokio::spawn(review(access, id, Review::Close(thread), commands));
        }
        AgentRequestKind::Reopen(thread) => {
            tokio::spawn(review(access, id, Review::Reopen(thread), commands));
        }
        AgentRequestKind::Resume(request) => {
            tokio::spawn(resume(access, id, request, commands));
        }
        AgentRequestKind::Peek { session, pane } => {
            tokio::spawn(peek(access, id, session, pane, commands));
        }
        AgentRequestKind::PushBranch(project) => {
            tokio::spawn(push_branch(access, id, project, commands));
        }
        AgentRequestKind::UpdateBoxSync { project, enabled } => {
            tokio::spawn(update_box_sync(access, id, project, enabled, commands));
        }
        AgentRequestKind::PlanPushAll => {
            tokio::spawn(push_all(access, id, GitEffect::DryRun, commands));
        }
        AgentRequestKind::PushAll => {
            tokio::spawn(push_all(access, id, GitEffect::Apply, commands));
        }
        AgentRequestKind::SearchClosed { query, page_token } => {
            tokio::spawn(search_closed(access, id, query, page_token, commands));
        }
    }
    None
}

/// Reads a page of the closed threads `query` finds and tells the window what it found.
async fn search_closed(
    access: ServerAccess,
    id: AgentRequestId,
    query: String,
    page_token: Option<String>,
    commands: mpsc::Sender<ShellCommand>,
) {
    let result = bounded(async {
        let client = access.connect().await?;
        let response = client
            .agents()
            .list_closed_agent_threads(request(pb::ListClosedAgentThreadsRequest {
                // A default page is far below `u32::MAX`.
                page_size: u32::try_from(AGENT_CLOSED_THREADS_PAGE_DEFAULT).unwrap_or(u32::MAX),
                page_token,
                query: Some(query),
            }))
            .await
            .map_err(RpcError::from)?
            .into_inner();
        let next_page_token =
            Some(response.next_page_token.clone()).filter(|token| !token.is_empty());
        let page = AgentClosedThreadsPage::try_from(response)
            .context("the server listed closed threads in a form this window can't read")?;
        anyhow::Ok(AgentOutcome::ClosedFound {
            listings: page.threads,
            next_page_token,
        })
    })
    .await;
    reply(&commands, id, result).await;
}

async fn update_box_sync(
    access: ServerAccess,
    id: AgentRequestId,
    project: gtl_models::projects::catalogue::ProjectId,
    enabled: Option<bool>,
    commands: mpsc::Sender<ShellCommand>,
) {
    let result = bounded(async {
        let client = access.connect().await?;
        client
            .git_projects()
            .update_project_box_sync(request(gtl_wire::v1::UpdateProjectBoxSyncRequest {
                project_id: project.to_string(),
                enabled,
            }))
            .await
            .map_err(|status| anyhow::anyhow!("{}", status.message()))?;
        Ok(AgentOutcome::Done)
    })
    .await;
    reply(&commands, id, result).await;
}

/// Bounds a push, which waits on GitHub over the network.
const PUSH_DURATION_MAX: Duration = Duration::from_secs(120);

/// Whether Push all pushes or only says what it would push.
#[derive(Clone, Copy)]
enum GitEffect {
    Apply,
    DryRun,
}

fn push_status(status: i32) -> BranchPushStatus {
    use gtl_wire::v1::RepositorySyncStatus;
    match RepositorySyncStatus::try_from(status) {
        Ok(RepositorySyncStatus::Pushed) => BranchPushStatus::Pushed,
        Ok(RepositorySyncStatus::WouldPush) => BranchPushStatus::WouldPush,
        Ok(RepositorySyncStatus::UpToDate) => BranchPushStatus::UpToDate,
        Ok(RepositorySyncStatus::Skip) => BranchPushStatus::Skipped,
        Ok(RepositorySyncStatus::Warning) => BranchPushStatus::Warned,
        _ => BranchPushStatus::Failed,
    }
}

fn push_result(result: gtl_wire::v1::RepositorySyncResult) -> anyhow::Result<BranchPushResult> {
    Ok(BranchPushResult {
        project: gtl_models::paths::ProjectName::try_new(result.project_name)
            .context("the server named no project")?,
        branch: result
            .branch
            .and_then(|branch| gtl_models::git::BranchName::try_new(branch).ok()),
        status: push_status(result.status),
        detail: result.detail,
    })
}

async fn push_branch(
    access: ServerAccess,
    id: AgentRequestId,
    project: gtl_models::projects::catalogue::ProjectId,
    commands: mpsc::Sender<ShellCommand>,
) {
    let pushed = async {
        let client = access.connect().await?;
        let mut request = tonic::Request::new(gtl_wire::v1::PushProjectBranchRequest {
            project_id: project.to_string(),
        });
        request.set_timeout(PUSH_DURATION_MAX);
        let result = client
            .git_projects()
            .push_project_branch(request)
            .await
            .map_err(|status| anyhow::anyhow!("{}", status.message()))?
            .into_inner()
            .result
            .context("the server sent no push result")?;
        push_result(result)
    }
    .await;
    let outcome = match pushed {
        Ok(result) => AgentOutcome::Pushed(result),
        Err(error) => AgentOutcome::Failed(format!("{error:#}")),
    };
    let _ = commands
        .send(ShellCommand::Agent(AgentReply { id, outcome }))
        .await;
}

/// Pushes, or with `GitEffect::DryRun` plans, every project that push-all exclusions leave in, as
/// `gtl push --all` does.
async fn push_all(
    access: ServerAccess,
    id: AgentRequestId,
    effect: GitEffect,
    commands: mpsc::Sender<ShellCommand>,
) {
    let pushed = async {
        let client = access.connect().await?;
        let mut request = tonic::Request::new(gtl_wire::v1::PushProjectRepositoriesRequest {
            dry_run: matches!(effect, GitEffect::DryRun),
            scope_filter: gtl_wire::v1::ProjectScopeFilter::All.into(),
        });
        request.set_timeout(PUSH_DURATION_MAX);
        let response = client
            .git_projects()
            .push_project_repositories(request)
            .await
            .map_err(|status| anyhow::anyhow!("{}", status.message()))?
            .into_inner();
        Ok::<_, anyhow::Error>(PushAllResults {
            results: response
                .selected
                .into_iter()
                .map(push_result)
                .collect::<anyhow::Result<_>>()?,
            excluded: response
                .excluded_project_names
                .into_iter()
                .filter_map(|name| gtl_models::paths::ProjectName::try_new(name).ok())
                .collect(),
        })
    }
    .await;
    let outcome = match pushed {
        Ok(results) => AgentOutcome::PushedAll(results),
        Err(error) => AgentOutcome::Failed(format!("{error:#}")),
    };
    let _ = commands
        .send(ShellCommand::Agent(AgentReply { id, outcome }))
        .await;
}

/// A review this host writes of a thread.
enum Review {
    Close(AgentThreadKey),
    Reopen(AgentThreadKey),
}

/// Closes or reopens a thread with this host's review and tells the window how that went.
async fn review(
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
async fn resume(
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
async fn answer(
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

/// Asks the server to have the app show `link` in its own window, raising it with
/// `activation_token`, and tells the window, which says on the item's row why when the app did
/// not.
async fn reveal(
    access: ServerAccess,
    id: AgentRequestId,
    app: AppId,
    link: AppLink,
    activation_token: Option<AppActivationToken>,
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
                activation_token: activation_token.map(|token| token.as_ref().to_owned()),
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

/// Reads the last lines of `pane` in `session`, on whichever machine runs it, and tells the
/// window.
async fn peek(
    access: ServerAccess,
    id: AgentRequestId,
    session: HostSession,
    pane: TerminalPaneId,
    commands: mpsc::Sender<ShellCommand>,
) {
    let result = bounded(async {
        let response = access
            .connect()
            .await?
            .terminal_sessions()
            .capture_terminal_session(host_request(pb::CaptureTerminalSessionRequest {
                session_name: session.name().to_string(),
                host: session.host().map(ToString::to_string),
                pane_id: Some(pane.get()),
                line_count: Some(PEEK_LINE_COUNT),
            }))
            .await
            .map_err(RpcError::from)?
            .into_inner();
        anyhow::Ok(AgentOutcome::Peeked(response.text))
    })
    .await;
    reply(&commands, id, result).await;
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
