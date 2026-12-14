//! Associates a Claude conversation, or a Codex thread pwf launched, with its dispatched tasks
//! across agent process restarts.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, ensure};
use pwf_client::agent_session::AgentSessionState;
use pwf_models::{
    claim::ConversationId,
    session::{Agent, CodexThreadId, SessionLaunchContext},
};
use rmcp::model::RequestMetaObject;

/// The `_meta` keys Codex sets on each tool call: the calling thread, then the session of the
/// thread that spawned it, which is that thread itself for a main thread.
const CODEX_META_KEYS: [&str; 2] = ["threadId", "sessionId"];

const CONTEXT_BYTES_MAX: usize = 1024;

pub(super) struct SessionContext {
    pub(super) launch: SessionLaunchContext,
    pub(super) takeover: bool,
    base_commit: Option<String>,
    path: Option<PathBuf>,
}

impl SessionContext {
    pub(super) fn from_environment(conversation_id: Option<&ConversationId>) -> Option<Self> {
        let launch = match std::env::var(SessionLaunchContext::ENVIRONMENT_VARIABLE) {
            Ok(value) => match parse_launch(&value) {
                Ok(launch) => Some(launch),
                Err(error) => {
                    eprintln!("pwf-mcp: ignoring PWF_SESSION: {error}");
                    return None;
                }
            },
            Err(std::env::VarError::NotPresent) => None,
            Err(error) => {
                eprintln!("pwf-mcp: ignoring PWF_SESSION: {error}");
                return None;
            }
        };
        let path = conversation_id.and_then(|conversation_id| {
            context_path(conversation_id)
                .inspect_err(|error| {
                    eprintln!("pwf-mcp: cannot restore the Claude session: {error:#}");
                })
                .ok()
        });
        Self::load(launch, path)
    }

    fn load(launch: Option<SessionLaunchContext>, path: Option<PathBuf>) -> Option<Self> {
        if let Some(path) = &path {
            match read_context(path) {
                Ok(Some((saved, base_commit)))
                    if launch.as_ref().is_none_or(|value| *value == saved) =>
                {
                    return Some(Self {
                        launch: saved,
                        takeover: false,
                        base_commit,
                        path: None,
                    });
                }
                Ok(_) => {}
                Err(error) => eprintln!("pwf-mcp: cannot restore {}: {error:#}", path.display()),
            }
        }
        launch.map(|launch| Self {
            path: (launch.agent == Agent::Claude).then_some(path).flatten(),
            launch,
            takeover: true,
            base_commit: None,
        })
    }

    /// A new claim on resume uses the calling thread's checkout without taking over.
    pub(super) const fn restored_codex(launch: SessionLaunchContext) -> Self {
        Self {
            launch,
            takeover: false,
            base_commit: None,
            path: None,
        }
    }

    /// Saves a fresh dispatch's baseline, or reuses the one recorded before a resume.
    pub(super) async fn prepare_base_commit(&self, directory: Option<&Path>) -> Option<String> {
        if !self.takeover && self.launch.agent == Agent::Claude {
            return self.base_commit.clone();
        }
        let base_commit = crate::claims::current_commit(directory?).await;
        if let Some(path) = &self.path {
            let stored = AgentSessionState {
                launch: self.launch.to_string(),
                base_commit: base_commit.clone(),
                working_directory: None,
            };
            if let Err(error) = stored.store_to(path) {
                eprintln!("pwf-mcp: cannot save {}: {error:#}", path.display());
            }
        }
        base_commit
    }
}

/// The Codex threads a tool call names in its request metadata, the calling thread's first.
pub(super) fn codex_threads(meta: &RequestMetaObject) -> Vec<CodexThreadId> {
    let mut threads: Vec<_> = CODEX_META_KEYS
        .iter()
        .filter_map(|key| meta.get(*key)?.as_str())
        .filter_map(|value| CodexThreadId::try_new(value.to_owned()).ok())
        .collect();
    threads.dedup();
    threads
}

pub(super) struct CodexDispatch {
    pub(super) launch: SessionLaunchContext,
    pub(super) directory: Option<PathBuf>,
}

/// Reads the dispatch pwf recorded when it launched the Codex thread `thread`, if it did.
pub(super) fn codex_thread_launch(thread: &CodexThreadId) -> Option<CodexDispatch> {
    let path = AgentSessionState::codex_thread_path(thread)?;
    read_context_of(&path, Agent::Codex)
        .inspect_err(|error| {
            eprintln!("pwf-mcp: cannot restore {}: {error:#}", path.display());
        })
        .ok()
        .flatten()
        .map(|(launch, saved)| CodexDispatch {
            launch,
            directory: saved.working_directory.filter(|path| path.is_absolute()),
        })
}

/// Reads the Claude conversation ID that Claude Code gives its MCP children.
pub(super) fn claude_conversation_id() -> Option<ConversationId> {
    let value = match std::env::var("CLAUDE_CODE_SESSION_ID") {
        Ok(value) => value,
        Err(std::env::VarError::NotPresent) => return None,
        Err(error) => {
            eprintln!("pwf-mcp: ignoring CLAUDE_CODE_SESSION_ID: {error}");
            return None;
        }
    };
    ConversationId::try_new(value)
        .inspect_err(|error| eprintln!("pwf-mcp: ignoring CLAUDE_CODE_SESSION_ID: {error}"))
        .ok()
}

fn context_path(conversation_id: &ConversationId) -> anyhow::Result<PathBuf> {
    let directory =
        AgentSessionState::directory(Agent::Claude).context("no platform state directory")?;
    Ok(directory.join(format!("{conversation_id}.json")))
}

fn parse_launch(value: &str) -> anyhow::Result<SessionLaunchContext> {
    ensure!(
        value.len() <= CONTEXT_BYTES_MAX,
        "session context is too large"
    );
    value.parse().map_err(Into::into)
}

fn read_context(path: &Path) -> anyhow::Result<Option<(SessionLaunchContext, Option<String>)>> {
    Ok(read_context_of(path, Agent::Claude)?.map(|(launch, saved)| (launch, saved.base_commit)))
}

fn read_context_of(
    path: &Path,
    agent: Agent,
) -> anyhow::Result<Option<(SessionLaunchContext, AgentSessionState)>> {
    let Some(stored) = AgentSessionState::load_from(path)? else {
        return Ok(None);
    };
    let launch = parse_launch(&stored.launch)?;
    ensure!(
        launch.agent == agent,
        "saved context is not a {agent} session"
    );
    ensure!(
        stored
            .base_commit
            .as_ref()
            .is_none_or(|value| (7..=64).contains(&value.len())
                && value.bytes().all(|byte| byte.is_ascii_hexdigit())),
        "invalid saved base commit"
    );
    Ok(Some((launch, stored)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_matching_conversation_restores_a_saved_dispatch() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("conversation-1.json");
        let launch = parse_launch("3f9c2e:claude:ALP-0001")?;
        AgentSessionState {
            launch: launch.to_string(),
            base_commit: Some("aaaaaaaaaaaa".into()),
            working_directory: None,
        }
        .store_to(&path)?;

        assert!(
            SessionContext::load(None, Some(directory.path().join("conversation-2.json")))
                .is_none()
        );
        let resumed = SessionContext::load(None, Some(path.clone())).unwrap();
        assert_eq!(resumed.launch, launch);
        assert!(!resumed.takeover);
        assert_eq!(resumed.base_commit.as_deref(), Some("aaaaaaaaaaaa"));

        let restarted = SessionContext::load(Some(launch), Some(path.clone())).unwrap();
        assert!(!restarted.takeover);

        let new_dispatch = parse_launch("8ab57d:claude:ALP-0002")?;
        let dispatched = SessionContext::load(Some(new_dispatch.clone()), Some(path)).unwrap();
        assert_eq!(dispatched.launch, new_dispatch);
        assert!(dispatched.takeover);
        assert!(dispatched.base_commit.is_none());
        Ok(())
    }

    #[test]
    fn invalid_saved_context_does_not_restore_or_block_a_fresh_dispatch() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("conversation-1.json");
        for source in [
            "{".to_string(),
            r#"{"launch":"invalid","base_commit":null}"#.into(),
            r#"{"launch":"3f9c2e:codex:ALP-0001","base_commit":null}"#.into(),
            r#"{"launch":"3f9c2e:claude:ALP-0001","base_commit":"HEAD~2"}"#.into(),
            format!(
                "{{\"launch\":\"3f9c2e:claude:ALP-0001\",\"base_commit\":null}}{}",
                " ".repeat(CONTEXT_BYTES_MAX)
            ),
        ] {
            std::fs::write(&path, source)?;
            assert!(SessionContext::load(None, Some(path.clone())).is_none());
            let launch = parse_launch("8ab57d:claude:ALP-0002")?;
            let dispatched =
                SessionContext::load(Some(launch.clone()), Some(path.clone())).unwrap();
            assert_eq!(dispatched.launch, launch);
            assert!(dispatched.takeover);
        }
        Ok(())
    }
}
