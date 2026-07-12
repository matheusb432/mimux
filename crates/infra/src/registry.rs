//! Name-keyed registry of `SessionHub`s. Lifts a session's seq space and replay
//! ring above the WebSocket connection so a reconnecting client resumes into the
//! same monotonic seq space instead of a fresh one.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use crate::hub::SessionHub;

pub struct SessionRegistry {
    hubs: Mutex<HashMap<String, (PathBuf, Arc<SessionHub>)>>,
    cap: usize,
}

impl SessionRegistry {
    #[must_use]
    pub fn new(cap: usize) -> Self {
        Self {
            hubs: Mutex::new(HashMap::new()),
            cap,
        }
    }

    /// Hub for `name` tied to `transcript`'s identity. A reconnect with the SAME
    /// transcript path reuses the existing `Arc` (same seq space, offset resumes).
    /// A `/clear` mints a new `session_id` and thus a new transcript path for the
    /// same name — that yields a FRESH hub (seq restarts, offset 0, re-announce).
    pub fn hub(&self, name: &str, transcript: &Path) -> Arc<SessionHub> {
        let mut hubs = self.hubs.lock().unwrap_or_else(PoisonError::into_inner);
        match hubs.get(name) {
            Some((path, hub)) if path == transcript => hub.clone(),
            _ => {
                let hub = Arc::new(SessionHub::new(self.cap));
                hubs.insert(name.to_string(), (transcript.to_path_buf(), hub.clone()));
                hub
            }
        }
    }

    pub fn evict(&self, name: &str) {
        self.hubs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(name);
    }

    /// Whether a hub is currently registered for `name`. Lets the rich handler
    /// confirm the entry it means to reclaim without minting one via [`hub`].
    ///
    /// [`hub`]: Self::hub
    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.hubs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hub_is_stable_across_calls_and_preserves_seq() {
        let reg = SessionRegistry::new(16);
        let path = PathBuf::from("/tmp/transcript-a.jsonl");
        let a = reg.hub("self", &path);
        let e1 = a.push(wire::Event::Output { text: "one".into() });
        // A second connection for the same name AND transcript path gets the
        // SAME hub and seq space.
        let b = reg.hub("self", &path);
        let e2 = b.push(wire::Event::Output { text: "two".into() });
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(e1.seq, 1);
        assert_eq!(e2.seq, 2, "seq continues, does not restart at 1");
    }

    #[test]
    fn changed_transcript_path_yields_a_fresh_hub_with_restarted_seq() {
        // A `/clear` mints a new session_id and thus a new transcript path for
        // the same zellij session name. The registry must swap in a fresh hub
        // rather than resuming into the old (now-stale) seq/offset space.
        let reg = SessionRegistry::new(16);
        let path_a = PathBuf::from("/tmp/transcript-a.jsonl");
        let path_b = PathBuf::from("/tmp/transcript-b.jsonl");
        let a = reg.hub("self", &path_a);
        let _ = a.push(wire::Event::Output { text: "one".into() });
        let _ = a.push(wire::Event::Output { text: "two".into() });

        let b = reg.hub("self", &path_b);
        assert!(
            !Arc::ptr_eq(&a, &b),
            "changed transcript path is a fresh hub"
        );
        assert!(b.is_empty(), "fresh hub has no history yet");
        let e = b.push(wire::Event::Output {
            text: "three".into(),
        });
        assert_eq!(e.seq, 1, "seq restarts on the new transcript's hub");
    }

    #[test]
    fn registry_evicts_on_demand() {
        use std::path::Path;
        let reg = SessionRegistry::new(16);
        let _ = reg.hub("s0", Path::new("/t/s0.jsonl"));
        let _ = reg.hub("s1", Path::new("/t/s1.jsonl"));
        reg.evict("s0");
        assert!(reg.contains("s1"));
        assert!(!reg.contains("s0"));
    }

    #[test]
    fn evict_drops_the_entry() {
        let reg = SessionRegistry::new(16);
        let path = PathBuf::from("/tmp/transcript-a.jsonl");
        let a = reg.hub("self", &path);
        let _ = a.push(wire::Event::Output { text: "x".into() });
        reg.evict("self");
        let b = reg.hub("self", &path);
        assert!(!Arc::ptr_eq(&a, &b), "post-evict hub is fresh");
    }
}
