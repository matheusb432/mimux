use std::{collections::HashMap, path::PathBuf};

use mimux_codex_locks::CodexLocks;
use mimux_models::agents::{AgentConversationId, AgentProcessLiveness};

/// A held lock in any home means the thread is running. A thread is gone when its recorded
/// locks are all free. Threads without lock files are omitted.
#[must_use]
pub fn codex_thread_liveness<'a>(
    homes: &[PathBuf],
    conversations: impl IntoIterator<Item = &'a AgentConversationId>,
) -> HashMap<AgentConversationId, AgentProcessLiveness> {
    let locks = CodexLocks::read();
    conversations
        .into_iter()
        .filter_map(|conversation| {
            let mut records = homes
                .iter()
                .filter_map(|home| match locks.is_held(home, conversation.as_ref()) {
                    Ok(Some(true)) => Some(AgentProcessLiveness::Running),
                    Ok(Some(false)) => Some(AgentProcessLiveness::Gone),
                    Ok(None) => None,
                    Err(_) => Some(AgentProcessLiveness::Unknown),
                })
                .peekable();
            records.peek()?;
            Some((
                conversation.clone(),
                AgentProcessLiveness::combined(records),
            ))
        })
        .collect()
}

#[cfg(all(test, target_os = "linux"))]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use std::path::Path;

    use super::*;

    fn conversation(raw: &str) -> AgentConversationId {
        AgentConversationId::try_new(raw.to_owned()).unwrap()
    }

    fn lock(home: &Path, raw: &str) -> std::fs::File {
        let directory = home.join("thread-writer-locks");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::File::create(directory.join(format!("{raw}.lock"))).unwrap()
    }

    #[test]
    fn a_thread_runs_while_any_home_holds_its_lock_and_is_gone_once_every_lock_is_free() {
        let root = tempfile::tempdir().unwrap();
        let (main, account) = (root.path().join(".codex"), root.path().join(".codex-work"));
        let homes = [main.clone(), account.clone()];
        let held_here = lock(&main, "held");
        held_here.lock().unwrap();
        lock(&account, "held");
        lock(&main, "free");
        lock(&account, ".coordination");
        let threads = [
            conversation("held"),
            conversation("free"),
            conversation("unrecorded"),
        ];

        let liveness = codex_thread_liveness(&homes, &threads);
        assert_eq!(
            liveness,
            HashMap::from([
                (conversation("held"), AgentProcessLiveness::Running),
                (conversation("free"), AgentProcessLiveness::Gone),
            ])
        );
        held_here.unlock().unwrap();
        let broken = root.path().join("broken");
        for thread in ["held", "free"] {
            let path = broken
                .join("thread-writer-locks")
                .join(format!("{thread}.lock"));
            std::fs::create_dir_all(path).unwrap();
        }
        let unreadable = codex_thread_liveness(&[main, broken], &threads);
        assert_eq!(
            unreadable,
            HashMap::from([
                (conversation("held"), AgentProcessLiveness::Unknown),
                (conversation("free"), AgentProcessLiveness::Unknown),
            ])
        );
    }

    #[test]
    fn a_flock_this_process_holds_reads_as_a_running_thread_from_the_kernels_table() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join(".codex");
        let file = lock(&home, "loaded");
        file.lock().unwrap();
        let liveness = codex_thread_liveness(&[home], &[conversation("loaded")]);
        file.unlock().unwrap();
        assert_eq!(
            liveness,
            HashMap::from([(conversation("loaded"), AgentProcessLiveness::Running)])
        );
    }
}
