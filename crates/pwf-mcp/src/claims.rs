//! Claims this agent process holds, kept alive by one server stream per task.
//!
//! A claim lasts while its stream stays open, so the server releases it when this process exits.
//! After a lost connection, including a server restart, the process restores its claims with
//! capped backoff until they are released or the process exits.

use std::{collections::HashMap, sync::Arc, time::Duration};

use pwf_client::{ClientError, Code, PwfClient, pb, task::TaskClaimStream};
use pwf_models::{claim::ConversationId, session::SessionLaunchContext};
use rmcp::{RoleServer, service::RequestContext};
use tokio::{sync::Mutex, task::JoinHandle};

use crate::ToolError;

const RECLAIM_DELAY: Duration = Duration::from_secs(2);
const RECLAIM_DELAY_MAX: Duration = Duration::from_secs(30);
const RECLAIM_TIMEOUT: Duration = Duration::from_secs(20);
const GIT_TIMEOUT: Duration = Duration::from_secs(5);

/// Who this process claims as: the dispatched session, or the connected agent.
#[derive(Debug, Clone)]
pub(crate) struct Claimant {
    pub(crate) agent: String,
    pub(crate) session_id: Option<String>,
    pub(crate) conversation_id: Option<ConversationId>,
}

impl Claimant {
    pub(crate) fn from_session(
        context: &SessionLaunchContext,
        conversation_id: Option<&ConversationId>,
    ) -> Self {
        Self::new(
            context.agent.as_str().to_string(),
            Some(context.session_id.to_string()),
            conversation_id,
        )
    }

    /// Names a claimant from the MCP client name, such as `claude-code` or `codex-mcp-client`.
    pub(crate) fn from_client_name(
        name: Option<&str>,
        conversation_id: Option<&ConversationId>,
    ) -> Self {
        let agent = match name {
            Some(name) if name.starts_with("claude") => "claude".to_string(),
            Some(name) if name.starts_with("codex") => "codex".to_string(),
            Some(name) => {
                let label: String = name
                    .chars()
                    .filter(|character| {
                        character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
                    })
                    .take(64)
                    .collect();
                if label.is_empty() {
                    "agent".to_string()
                } else {
                    label
                }
            }
            None => "agent".to_string(),
        };
        Self::new(agent, None, conversation_id)
    }

    /// Only Claude claimants carry the conversation: other agents can inherit a parent Claude
    /// conversation's environment.
    fn new(
        agent: String,
        session_id: Option<String>,
        conversation_id: Option<&ConversationId>,
    ) -> Self {
        Self {
            conversation_id: conversation_id.filter(|_| agent == "claude").cloned(),
            agent,
            session_id,
        }
    }
}

pub(crate) enum ClaimResult {
    Granted(pb::TaskClaim),
    Held(pb::TaskClaim),
}

struct HeldTask {
    /// Commit checked out when the claim started; completion reports the commits since then.
    base_commit: Option<String>,
    keeper: JoinHandle<()>,
}

#[derive(Default)]
pub(crate) struct ClaimHolder {
    held: Mutex<HashMap<String, HeldTask>>,
}

impl ClaimHolder {
    pub(crate) async fn claim(
        self: &Arc<Self>,
        client: Arc<PwfClient>,
        task_id: String,
        claimant: Claimant,
        takeover: bool,
        context: &RequestContext<RoleServer>,
    ) -> Result<ClaimResult, ToolError> {
        self.claim_with_base(
            client,
            task_id,
            claimant,
            takeover,
            current_commit().await,
            Some(context),
        )
        .await
    }

    pub(crate) async fn claim_with_base(
        self: &Arc<Self>,
        client: Arc<PwfClient>,
        task_id: String,
        claimant: Claimant,
        takeover: bool,
        base_commit: Option<String>,
        context: Option<&RequestContext<RoleServer>>,
    ) -> Result<ClaimResult, ToolError> {
        let request = pb::ClaimTaskRequest {
            task_id: task_id.clone(),
            agent: claimant.agent,
            takeover,
            session_id: claimant.session_id,
            conversation_id: claimant.conversation_id.map(ConversationId::into_inner),
        };
        let mut stream = client.task().claim_task(request.clone()).await?;
        let claim = match first_event(&mut stream).await? {
            pb::claim_task_response::Event::Granted(claim) => claim,
            pb::claim_task_response::Event::Held(holder) => return Ok(ClaimResult::Held(holder)),
            pb::claim_task_response::Event::Released(_) => {
                return Err(ToolError::UnexpectedResponse(
                    "claim released before it was granted",
                ));
            }
        };
        let holder = Arc::clone(self);
        let keeper_task_id = claim.task_id.clone();
        let mut held = self.held.lock().await;
        if context.is_some_and(|context| context.ct.is_cancelled()) {
            return Err(ToolError::ClaimCancelled);
        }
        let keeper = tokio::spawn(async move {
            keep(client, stream, request).await;
            holder.held.lock().await.remove(&keeper_task_id);
        });
        if let Some(previous) = held.insert(
            claim.task_id.clone(),
            HeldTask {
                base_commit,
                keeper,
            },
        ) {
            previous.keeper.abort();
        }
        Ok(ClaimResult::Granted(claim))
    }

    /// Closes the claim stream, which releases the claim on the server.
    pub(crate) async fn release(&self, task_id: &str) -> bool {
        match self.held.lock().await.remove(task_id) {
            Some(task) => {
                task.keeper.abort();
                true
            }
            None => false,
        }
    }

    pub(crate) async fn holds(&self, task_id: &str) -> bool {
        self.held.lock().await.contains_key(task_id)
    }

    /// Returns `base..HEAD` when commits were added since this process claimed the task.
    pub(crate) async fn commits_since_claim(&self, task_id: &str) -> Option<String> {
        let base = self.held.lock().await.get(task_id)?.base_commit.clone()?;
        let head = current_commit().await?;
        (head != base).then(|| format!("{base}..{head}"))
    }
}

async fn first_event(
    stream: &mut TaskClaimStream,
) -> Result<pb::claim_task_response::Event, ToolError> {
    stream
        .next()
        .await?
        .and_then(|response| response.event)
        .ok_or(ToolError::UnexpectedResponse(
            "claim stream ended without an answer",
        ))
}

/// Holds the stream until the server ends the claim; a lost connection claims again.
async fn keep(client: Arc<PwfClient>, mut stream: TaskClaimStream, request: pb::ClaimTaskRequest) {
    loop {
        match stream.next().await {
            Ok(Some(response)) if is_server_stopping(response.event.as_ref()) => {}
            Ok(Some(_)) => return,
            Ok(None) => {}
            Err(error) => {
                eprintln!("pwf-mcp: lost the claim on {}: {error}", request.task_id);
                if !can_reclaim(&error) {
                    return;
                }
            }
        }
        drop(stream);
        let Some(reclaimed) = reclaim(&client, &request).await else {
            return;
        };
        stream = reclaimed;
    }
}

fn is_server_stopping(event: Option<&pb::claim_task_response::Event>) -> bool {
    matches!(
        event,
        Some(pb::claim_task_response::Event::Released(released))
            if released.reason == pb::TaskClaimReleaseReason::ServerStopping as i32
    )
}

fn can_reclaim(error: &ClientError) -> bool {
    match error {
        ClientError::Unanswered(_) => true,
        ClientError::Rpc(status) => matches!(
            status.code(),
            Code::Unavailable | Code::DeadlineExceeded | Code::Cancelled | Code::ResourceExhausted
        ),
        _ => false,
    }
}

/// The keeper is aborted on release, so retries cannot outlive this process's claim.
async fn reclaim(client: &PwfClient, request: &pb::ClaimTaskRequest) -> Option<TaskClaimStream> {
    let request = pb::ClaimTaskRequest {
        takeover: false,
        ..request.clone()
    };
    let mut delay = RECLAIM_DELAY;
    loop {
        tokio::time::sleep(delay).await;
        let result = tokio::time::timeout(RECLAIM_TIMEOUT, async {
            let mut stream = client.task().claim_task(request.clone()).await?;
            let response = stream.next().await?;
            Ok::<_, ClientError>((stream, response))
        })
        .await;
        match result {
            Ok(Ok((stream, Some(response)))) => match response.event {
                Some(pb::claim_task_response::Event::Granted(_)) => return Some(stream),
                event if is_server_stopping(event.as_ref()) => {}
                _ => return None,
            },
            Ok(Err(error)) if !can_reclaim(&error) => {
                eprintln!(
                    "pwf-mcp: stopped restoring the claim on {}: {error}",
                    request.task_id
                );
                return None;
            }
            _ => {}
        }
        delay = delay.saturating_mul(2).min(RECLAIM_DELAY_MAX);
    }
}

/// Reads the working directory's `HEAD`, or `None` outside a Git checkout.
///
/// A task owns the Git process so that a caller's cancellation or the timeout kills it and waits
/// for its exit. Tokio reaps a dropped child only when its runtime next wakes for another reason,
/// which would leave a cancelled lookup's process behind until the agent's next request.
pub(super) async fn current_commit() -> Option<String> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    tokio::spawn(read_commit(sender));
    receiver.await.ok().flatten()
}

async fn read_commit(mut sender: tokio::sync::oneshot::Sender<Option<String>>) {
    let Ok(mut git) = tokio::process::Command::new("git")
        .args(["rev-parse", "--short=12", "HEAD"])
        .kill_on_drop(true)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        let _ = sender.send(None);
        return;
    };
    let commit = tokio::select! {
        commit = commit_output(&mut git) => commit,
        () = sender.closed() => None,
        () = tokio::time::sleep(GIT_TIMEOUT) => None,
    };
    if commit.is_none() {
        let _ = git.kill().await;
    }
    let _ = sender.send(commit);
}

async fn commit_output(git: &mut tokio::process::Child) -> Option<String> {
    use tokio::io::AsyncReadExt as _;

    let mut stdout = git.stdout.take()?;
    let mut output = Vec::new();
    let (status, read) = tokio::join!(git.wait(), stdout.read_to_end(&mut output));
    read.ok()?;
    if !status.ok()?.success() {
        return None;
    }
    let commit = String::from_utf8(output).ok()?;
    let commit = commit.trim();
    (!commit.is_empty()).then(|| commit.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_names_map_to_short_agent_labels_and_only_claude_names_its_conversation() {
        let conversation_id = ConversationId::try_new("conversation-1").unwrap();
        for (name, agent, conversation) in [
            (Some("claude-code"), "claude", Some(&conversation_id)),
            (Some("codex-mcp-client"), "codex", None),
            (Some("my editor/2"), "myeditor2", None),
            (Some("///"), "agent", None),
            (None, "agent", None),
        ] {
            let claimant = Claimant::from_client_name(name, Some(&conversation_id));
            assert_eq!(claimant.agent, agent, "{name:?}");
            assert_eq!(claimant.conversation_id.as_ref(), conversation, "{name:?}");
        }
    }
}
