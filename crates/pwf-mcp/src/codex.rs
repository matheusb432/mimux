//! A shared Codex child serves multiple threads. Each dispatch owns its claim streams,
//! including claims made through a subagent, until Codex unloads the thread.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use mimux_codex_locks::{CodexLocks, default_codex_home};
use pwf_models::session::CodexThreadId;
use rmcp::model::RequestMetaObject;
use tokio::sync::{Mutex, OnceCell};

use crate::{
    ToolError, Tools, claim_session_tasks,
    claims::ClaimHolder,
    session_context::{self, CodexDispatch, SessionContext},
};

const THREADS_MAX: usize = 256;
const LOCK_CHECK_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct CodexThreads {
    known: Mutex<HashMap<CodexThreadId, Arc<Thread>>>,
}

struct Thread {
    dispatch: Option<CodexDispatch>,
    claims: Arc<ClaimHolder>,
    restored: OnceCell<()>,
}

impl CodexThreads {
    async fn thread(self: &Arc<Self>, id: CodexThreadId) -> Result<Arc<Thread>, ToolError> {
        let mut known = self.known.lock().await;
        if let Some(thread) = known.get(&id) {
            return Ok(thread.clone());
        }
        if known.is_empty()
            && let Some(home) = default_codex_home()
        {
            tokio::spawn(self.clone().watch(home));
        }
        if known.len() >= THREADS_MAX {
            known.retain(|_, thread| {
                Arc::strong_count(thread) > 1
                    || Arc::strong_count(&thread.claims) > 1
                    || !thread.claims.is_idle()
            });
            if known.len() >= THREADS_MAX {
                return Err(ToolError::InvalidInput(
                    "too many active Codex threads".into(),
                ));
            }
        }
        let thread = Arc::new(Thread {
            dispatch: session_context::codex_thread_launch(&id),
            claims: Arc::default(),
            restored: OnceCell::new(),
        });
        known.insert(id, thread.clone());
        Ok(thread)
    }

    async fn watch(self: Arc<Self>, home: PathBuf) {
        loop {
            tokio::time::sleep(LOCK_CHECK_INTERVAL).await;
            let mut known = self.known.lock().await;
            let locks = CodexLocks::read();
            known.retain(|id, _| !matches!(locks.is_held(&home, id.as_ref()), Ok(Some(false))));
            if known.is_empty() {
                return;
            }
        }
    }
}

impl Tools {
    pub(super) async fn for_call(&self, meta: &RequestMetaObject) -> Result<Self, ToolError> {
        let mut caller = self.clone();
        let mut owner = None;
        for id in session_context::codex_threads(meta) {
            let thread = self.codex_threads.thread(id).await?;
            let dispatched = thread.dispatch.is_some();
            owner = Some(thread);
            if dispatched {
                break;
            }
        }
        let Some(thread) = owner else {
            return Ok(caller);
        };
        let dispatch = thread.dispatch.as_ref();
        let saved = dispatch.and_then(|dispatch| dispatch.directory.as_deref());
        let embedded = self.session.is_some()
            && dispatch.is_none_or(|dispatch| self.session.as_ref() == Some(&dispatch.launch));
        let fallback = if embedded {
            saved.or(self.directory.as_deref())
        } else {
            saved
        };
        caller.directory = call_directory(workspace(meta), fallback).map(Path::to_path_buf);
        if embedded {
            return Ok(caller);
        }
        caller.claims = thread.claims.clone();
        if let Some(dispatch) = dispatch {
            caller.session = Some(dispatch.launch.clone());
            thread
                .restored
                .get_or_init(|| {
                    claim_session_tasks(
                        &caller,
                        SessionContext::restored_codex(dispatch.launch.clone()),
                    )
                })
                .await;
        }
        Ok(caller)
    }
}

/// Codex reports the Git root as the workspace key. Its Git lookup can still be pending.
fn workspace(meta: &RequestMetaObject) -> Option<&Path> {
    let workspaces = meta
        .get("x-codex-turn-metadata")?
        .get("workspaces")?
        .as_object()?;
    if workspaces.len() != 1 {
        return None;
    }
    let path = Path::new(workspaces.keys().next()?);
    path.is_absolute().then_some(path)
}

fn call_directory<'a>(workspace: Option<&'a Path>, saved: Option<&'a Path>) -> Option<&'a Path> {
    match (workspace, saved) {
        (Some(root), Some(directory)) if directory.starts_with(root) => Some(directory),
        (Some(root), _) => Some(root),
        (None, directory) => directory,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nested_project_keeps_its_directory_until_the_thread_changes_checkouts() {
        let project = Path::new("/workspace/alpha");
        let other = Path::new("/workspace.other");
        assert_eq!(
            call_directory(Some(Path::new("/workspace")), Some(project)),
            Some(project)
        );
        assert_eq!(call_directory(Some(other), Some(project)), Some(other));
        assert_eq!(call_directory(None, Some(project)), Some(project));
    }
}
