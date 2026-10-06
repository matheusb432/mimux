//! Application-owned terminal quick-read detection and logical-session history.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
};

use mimux_models::{ProjectQuickReadPolicy, RecentFilePath, RecentFiles, SessionName};
use tokio::sync::watch;

mod detector;
pub mod get_terminal_quick_read_policy;
pub mod record_terminal_quick_read;

const TERMINAL_QUICK_READ_SESSION_CAPACITY: usize = 128;
const TERMINAL_QUICK_READ_BATCH_CAPACITY: usize = 32;

/// A path-shaped token extracted from terminal output.
#[derive(Debug, Eq, PartialEq)]
pub struct TerminalQuickReadCandidate(String);

/// Retains the newest distinct candidates in last-occurrence order, up to the batch capacity.
#[derive(Debug, Default)]
pub struct TerminalQuickReadBatch {
    candidates: Vec<TerminalQuickReadCandidate>,
}

impl TerminalQuickReadBatch {
    pub fn push(&mut self, candidate: TerminalQuickReadCandidate) {
        if let Some(index) = self.candidates.iter().position(|entry| *entry == candidate) {
            self.candidates.remove(index);
        } else if self.candidates.len() == TERMINAL_QUICK_READ_BATCH_CAPACITY {
            self.candidates.remove(0);
        }
        self.candidates.push(candidate);
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.candidates.is_empty()
    }
}

/// Incrementally extracts quick-read candidates from raw terminal output.
pub struct TerminalQuickReadIngestor {
    detector: detector::TerminalPathDetector,
}

impl TerminalQuickReadIngestor {
    #[must_use]
    pub fn new() -> Self {
        Self {
            detector: detector::TerminalPathDetector::new(),
        }
    }

    /// Preserves parser state between chunks and returns only newly completed candidates.
    #[inline]
    pub fn ingest(&mut self, bytes: &[u8]) -> Vec<TerminalQuickReadCandidate> {
        self.detector.advance(bytes)
    }
}

impl Default for TerminalQuickReadIngestor {
    fn default() -> Self {
        Self::new()
    }
}

/// Application state for recent files scoped to logical terminal sessions.
#[derive(Clone, Default)]
pub struct TerminalQuickReadSessions {
    state: Arc<Mutex<TerminalQuickReadRegistryState>>,
}

#[derive(Default)]
struct TerminalQuickReadRegistryState {
    sessions: HashMap<SessionName, TerminalQuickReadSession>,
    clock: u64,
}

struct TerminalQuickReadSession {
    policy: ProjectQuickReadPolicy,
    files: RecentFiles,
    updates: watch::Sender<RecentFiles>,
    touched_at: u64,
}

/// Mutable quick-read recording state for one logical terminal session.
pub struct TerminalQuickReadSessionState {
    policy: ProjectQuickReadPolicy,
    session_name: SessionName,
    sessions: TerminalQuickReadSessions,
    home_directory: Option<PathBuf>,
}

impl TerminalQuickReadSessionState {
    #[must_use]
    pub fn new(session_name: SessionName, sessions: TerminalQuickReadSessions) -> Self {
        Self {
            policy: ProjectQuickReadPolicy::default(),
            session_name,
            sessions,
            home_directory: None,
        }
    }

    /// Updates recording and immediately removes history disallowed by the project setting.
    pub fn configure(&mut self, policy: ProjectQuickReadPolicy) {
        let mut state = lock_recover(&self.sessions.state);
        if let Some(session) = state.sessions.get_mut(&self.session_name) {
            session.policy.clone_from(&policy);
            let before = session.files.len();
            session.files.retain(|path| policy.allows(path.as_path()));
            if before != session.files.len() {
                session.updates.send_replace(session.files.clone());
            }
        }
        self.policy = policy;
    }

    #[must_use]
    pub fn session_name(&self) -> &SessionName {
        &self.session_name
    }
}

/// A replayable stream of recent-file snapshots for one logical terminal session.
pub struct TerminalQuickReadUpdates {
    receiver: watch::Receiver<RecentFiles>,
}

impl TerminalQuickReadUpdates {
    #[must_use]
    pub fn snapshot(&self) -> RecentFiles {
        self.receiver.borrow().clone()
    }

    /// Waits for the next snapshot, or returns `None` after the session is removed.
    pub async fn changed(&mut self) -> Option<RecentFiles> {
        self.receiver.changed().await.ok()?;
        Some(self.receiver.borrow_and_update().clone())
    }
}

fn lock_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl TerminalQuickReadSessions {
    /// Subscribes to a session snapshot, creating it and evicting the least recently touched entry
    /// if full.
    #[must_use]
    pub fn subscribe(&self, session_name: &SessionName) -> TerminalQuickReadUpdates {
        let mut state = lock_recover(&self.state);
        state.clock = state.clock.saturating_add(1);
        let touched_at = state.clock;
        if !state.sessions.contains_key(session_name) {
            evict_oldest_if_full(&mut state);
            let files = RecentFiles::default();
            let (updates, _) = watch::channel(files.clone());
            state.sessions.insert(
                session_name.clone(),
                TerminalQuickReadSession {
                    policy: ProjectQuickReadPolicy::default(),
                    files,
                    updates,
                    touched_at,
                },
            );
        }
        if let Some(session) = state.sessions.get_mut(session_name) {
            session.touched_at = touched_at;
            return TerminalQuickReadUpdates {
                receiver: session.updates.subscribe(),
            };
        }
        let (updates, receiver) = watch::channel(RecentFiles::default());
        drop(updates);
        TerminalQuickReadUpdates { receiver }
    }

    pub fn remove(&self, session_name: &SessionName) {
        lock_recover(&self.state).sessions.remove(session_name);
    }

    pub fn retain_live(&self, session_names: &[SessionName]) {
        let live = session_names.iter().cloned().collect::<HashSet<_>>();
        lock_recover(&self.state)
            .sessions
            .retain(|session_name, _| live.contains(session_name));
    }

    fn record(
        &self,
        session_name: &SessionName,
        paths: impl IntoIterator<Item = RecentFilePath>,
    ) -> bool {
        let mut paths = paths.into_iter().peekable();
        if paths.peek().is_none() {
            return false;
        }
        let mut state = lock_recover(&self.state);
        state.clock = state.clock.saturating_add(1);
        let touched_at = state.clock;
        let Some(session) = state.sessions.get_mut(session_name) else {
            return false;
        };
        session.touched_at = touched_at;
        let mut files = session.files.clone();
        for path in paths {
            // A committed policy change may have pruned the registry while resolution was running.
            if session.policy.allows(path.as_path()) {
                files.record(path);
            }
        }
        if files == session.files {
            return false;
        }
        session.files = files;
        session.updates.send_replace(session.files.clone());
        true
    }
}

fn evict_oldest_if_full(state: &mut TerminalQuickReadRegistryState) {
    if state.sessions.len() < TERMINAL_QUICK_READ_SESSION_CAPACITY {
        return;
    }
    let oldest = state
        .sessions
        .iter()
        .min_by_key(|(_, session)| session.touched_at)
        .map(|(session_name, _)| session_name.clone());
    if let Some(oldest) = oldest {
        state.sessions.remove(&oldest);
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::RECENT_FILES_MAX;

    use super::*;

    fn session_name(value: &str) -> SessionName {
        SessionName::try_new(value.to_owned()).unwrap()
    }

    fn recent_file(index: usize) -> RecentFilePath {
        RecentFilePath::try_new(format!("/tmp/{index}.md").into()).unwrap()
    }

    #[test]
    fn batches_keep_the_newest_distinct_candidates_in_last_occurrence_order() {
        let mut batch = TerminalQuickReadBatch::default();
        for index in 0..=TERMINAL_QUICK_READ_BATCH_CAPACITY {
            batch.push(TerminalQuickReadCandidate(format!("{index}.md")));
        }
        batch.push(TerminalQuickReadCandidate("1.md".to_owned()));

        let mut expected = (2..=TERMINAL_QUICK_READ_BATCH_CAPACITY)
            .map(|index| format!("{index}.md"))
            .collect::<Vec<_>>();
        expected.push("1.md".to_owned());
        assert_eq!(
            batch
                .candidates
                .into_iter()
                .map(|candidate| candidate.0)
                .collect::<Vec<_>>(),
            expected
        );
    }

    #[test]
    fn sessions_are_isolated_and_replay_the_current_snapshot() {
        let sessions = TerminalQuickReadSessions::default();
        let first = session_name("first");
        let second = session_name("second");
        let first_updates = sessions.subscribe(&first);
        let second_updates = sessions.subscribe(&second);

        assert!(sessions.record(&first, [recent_file(1)]));

        assert_eq!(first_updates.snapshot().len(), 1);
        assert!(second_updates.snapshot().is_empty());
        assert_eq!(
            sessions.subscribe(&first).snapshot(),
            first_updates.snapshot()
        );
    }

    #[test]
    fn histories_are_newest_first_deduplicated_and_bounded() {
        let sessions = TerminalQuickReadSessions::default();
        let session = session_name("work");
        let updates = sessions.subscribe(&session);
        for index in 0..=RECENT_FILES_MAX {
            assert!(sessions.record(&session, [recent_file(index)]));
        }

        let snapshot = updates.snapshot();
        assert_eq!(snapshot.len(), RECENT_FILES_MAX);
        assert_eq!(
            snapshot.iter().next().unwrap().to_string(),
            format!("/tmp/{RECENT_FILES_MAX}.md")
        );
        assert!(!snapshot.iter().any(|path| path.to_string() == "/tmp/0.md"));

        assert!(sessions.record(&session, [recent_file(5)]));
        assert_eq!(
            updates.snapshot().iter().next().unwrap().to_string(),
            "/tmp/5.md"
        );
        assert!(!sessions.record(&session, [recent_file(5)]));
    }

    #[test]
    fn removing_a_session_discards_its_history() {
        let sessions = TerminalQuickReadSessions::default();
        let session = session_name("work");
        let updates = sessions.subscribe(&session);
        sessions.record(&session, [recent_file(1)]);

        sessions.remove(&session);

        assert!(updates.receiver.has_changed().is_err());
        assert!(sessions.subscribe(&session).snapshot().is_empty());
    }

    #[test]
    fn retaining_live_sessions_removes_only_stale_histories() {
        let sessions = TerminalQuickReadSessions::default();
        let live = session_name("live");
        let stale = session_name("stale");
        let live_updates = sessions.subscribe(&live);
        let stale_updates = sessions.subscribe(&stale);
        sessions.record(&live, [recent_file(1)]);
        sessions.record(&stale, [recent_file(2)]);

        sessions.retain_live(std::slice::from_ref(&live));

        assert!(live_updates.receiver.has_changed().is_ok());
        assert_eq!(live_updates.snapshot().len(), 1);
        assert!(stale_updates.receiver.has_changed().is_err());
        assert!(sessions.subscribe(&stale).snapshot().is_empty());
    }

    #[test]
    fn replaying_a_batch_does_not_publish_intermediate_history_changes() {
        let sessions = TerminalQuickReadSessions::default();
        let session = session_name("work");
        let mut updates = sessions.subscribe(&session);
        assert!(sessions.record(&session, [recent_file(1), recent_file(2)]));
        updates.receiver.borrow_and_update();

        assert!(!sessions.record(&session, [recent_file(1), recent_file(2)]));
        assert!(!updates.receiver.has_changed().unwrap());
    }

    #[test]
    fn registry_evicts_the_oldest_session_and_preserves_recently_touched_sessions() {
        let sessions = TerminalQuickReadSessions::default();
        let mut updates = Vec::new();
        for index in 0..TERMINAL_QUICK_READ_SESSION_CAPACITY {
            let session = session_name(&format!("session-{index}"));
            updates.push((session.clone(), sessions.subscribe(&session)));
        }
        let _recently_touched = sessions.subscribe(&updates[0].0);

        let overflow = session_name("overflow");
        let _overflow_updates = sessions.subscribe(&overflow);

        assert!(updates[0].1.receiver.has_changed().is_ok());
        assert!(updates[1].1.receiver.has_changed().is_err());
    }
}
