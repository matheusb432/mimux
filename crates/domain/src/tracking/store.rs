//! The tracked-agents store aggregate and its pure state transitions —
//! values in, mutated aggregate out; the clock is always a parameter.

use std::collections::BTreeMap;

use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};

use super::{AgentRecord, AgentStatus};

/// How long an `Ended` record survives before `prune_ended` drops it.
pub const RETENTION: Duration = Duration::days(7);

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AgentsStore {
    pub version: u8,
    #[serde(default)]
    pub sessions: BTreeMap<String, AgentRecord>,
}

impl Default for AgentsStore {
    fn default() -> Self {
        Self {
            version: 1,
            sessions: BTreeMap::new(),
        }
    }
}

fn rfc3339(t: OffsetDateTime) -> String {
    t.format(&Rfc3339).unwrap_or_default()
}

/// `SessionStart`: `startup`/`clear` begin a fresh run (reset `turn_count`/
/// `started_at`); `resume`/`compact` update `cwd`/`last_seen` in place,
/// preserving history.
pub fn apply_session_start(
    store: &mut AgentsStore,
    session: &str,
    cwd: &str,
    source: &str,
    now: OffsetDateTime,
) {
    let now_s = rfc3339(now);
    let fresh = matches!(source, "startup" | "clear");
    let entry = store
        .sessions
        .entry(session.to_string())
        .or_insert_with(|| AgentRecord {
            agent: "claude".into(),
            cwd: cwd.to_string(),
            started_at: now_s.clone(),
            last_seen: now_s.clone(),
            turn_count: 0,
            status: AgentStatus::Running,
            ended_at: None,
            session_id: None,
            title: None,
            transcript_path: None,
        });
    entry.cwd = cwd.to_string();
    entry.last_seen.clone_from(&now_s);
    entry.status = AgentStatus::Running;
    entry.ended_at = None;
    if fresh {
        entry.turn_count = 0;
        entry.started_at = now_s;
    }
}

/// `Stop`: bumps `turn_count` and `last_seen`. No-op for a session with no
/// tracked record (e.g. `Stop` fired before any `SessionStart` was observed).
pub fn apply_stop(store: &mut AgentsStore, session: &str, now: OffsetDateTime) {
    if let Some(entry) = store.sessions.get_mut(session) {
        entry.turn_count += 1;
        entry.last_seen = rfc3339(now);
    }
}

/// Records which Claude session a multiplexer session currently is, plus its
/// title and native transcript path. When the incoming `session_id` differs
/// from the stored one (e.g. `/clear` started a new conversation), the title
/// and transcript path are overwritten even with `None` — stale identity must
/// not survive its session. When the id is unchanged, a `None` (registry or
/// payload miss) keeps the last-known value. No-op for an untracked session,
/// like [`apply_stop`].
pub fn apply_identity(
    store: &mut AgentsStore,
    session: &str,
    session_id: &str,
    title: Option<String>,
    transcript_path: Option<String>,
) {
    if let Some(entry) = store.sessions.get_mut(session) {
        let id_changed = entry.session_id.as_deref() != Some(session_id);
        entry.session_id = Some(session_id.to_string());
        if id_changed || title.is_some() {
            entry.title = title;
        }
        if id_changed || transcript_path.is_some() {
            entry.transcript_path = transcript_path;
        }
    }
}

/// `SessionEnd`: marks the record `Ended`. No-op for an unknown session.
pub fn apply_session_end(store: &mut AgentsStore, session: &str, now: OffsetDateTime) {
    if let Some(entry) = store.sessions.get_mut(session) {
        entry.status = AgentStatus::Ended;
        entry.ended_at = Some(rfc3339(now));
        entry.last_seen = rfc3339(now);
    }
}

/// Flips any `Running` record whose session no longer appears in `live` to
/// `Ended` — catches multiplexer sessions killed abruptly, which never fire
/// `SessionEnd`. Returns whether anything changed, so the caller only
/// persists when needed.
pub fn reconcile_with_live(store: &mut AgentsStore, live: &[String], now: OffsetDateTime) -> bool {
    let mut changed = false;
    for (name, record) in &mut store.sessions {
        if record.status == AgentStatus::Running && !live.contains(name) {
            record.status = AgentStatus::Ended;
            record.ended_at = Some(rfc3339(now));
            changed = true;
        }
    }
    changed
}

/// Drops `Ended` records whose `ended_at` is older than `retention`. A record
/// with no parseable `ended_at` is kept (never guess-prune). Returns whether
/// anything was removed.
pub fn prune_ended(store: &mut AgentsStore, now: OffsetDateTime, retention: Duration) -> bool {
    let cutoff = now - retention;
    let before = store.sessions.len();
    store.sessions.retain(|_, r| {
        if r.status != AgentStatus::Ended {
            return true;
        }
        match r
            .ended_at
            .as_deref()
            .and_then(|s| OffsetDateTime::parse(s, &Rfc3339).ok())
        {
            Some(ended_at) => ended_at >= cutoff,
            None => true,
        }
    });
    store.sessions.len() != before
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;

    #[test]
    fn session_start_startup_resets_counters_and_records_cwd() {
        let mut store = AgentsStore::default();
        let t0 = datetime!(2026 - 07 - 01 09:00:00 UTC);
        apply_session_start(&mut store, "cfg", "/home/u/projects/loom", "startup", t0);
        let r = store.sessions.get("cfg").unwrap();
        assert_eq!(r.cwd, "/home/u/projects/loom");
        assert_eq!(r.turn_count, 0);
        assert_eq!(r.status, AgentStatus::Running);
        assert_eq!(r.started_at, "2026-07-01T09:00:00Z");
    }

    #[test]
    fn session_start_resume_preserves_turn_count_and_started_at() {
        let mut store = AgentsStore::default();
        let t0 = datetime!(2026 - 07 - 01 09:00:00 UTC);
        apply_session_start(&mut store, "cfg", "/repo", "startup", t0);
        apply_stop(&mut store, "cfg", t0);
        apply_stop(&mut store, "cfg", t0);
        let t1 = datetime!(2026 - 07 - 01 10:00:00 UTC);
        apply_session_start(&mut store, "cfg", "/repo", "resume", t1);
        let r = store.sessions.get("cfg").unwrap();
        assert_eq!(r.turn_count, 2);
        assert_eq!(r.started_at, "2026-07-01T09:00:00Z");
        assert_eq!(r.last_seen, "2026-07-01T10:00:00Z");
    }

    #[test]
    fn session_start_clear_resets_counters_like_startup() {
        let mut store = AgentsStore::default();
        let t0 = datetime!(2026 - 07 - 01 09:00:00 UTC);
        apply_session_start(&mut store, "cfg", "/repo", "startup", t0);
        apply_stop(&mut store, "cfg", t0);
        let t1 = datetime!(2026 - 07 - 01 09:30:00 UTC);
        apply_session_start(&mut store, "cfg", "/repo", "clear", t1);
        let r = store.sessions.get("cfg").unwrap();
        assert_eq!(r.turn_count, 0);
        assert_eq!(r.started_at, "2026-07-01T09:30:00Z");
    }

    #[test]
    fn stop_increments_turn_count_and_last_seen() {
        let mut store = AgentsStore::default();
        let t0 = datetime!(2026 - 07 - 01 09:00:00 UTC);
        apply_session_start(&mut store, "cfg", "/repo", "startup", t0);
        let t1 = datetime!(2026 - 07 - 01 09:05:00 UTC);
        apply_stop(&mut store, "cfg", t1);
        let r = store.sessions.get("cfg").unwrap();
        assert_eq!(r.turn_count, 1);
        assert_eq!(r.last_seen, "2026-07-01T09:05:00Z");
    }

    #[test]
    fn apply_identity_records_id_and_title() {
        let mut store = AgentsStore::default();
        let t0 = datetime!(2026 - 07 - 01 09:00:00 UTC);
        apply_session_start(&mut store, "cfg", "/repo", "startup", t0);
        apply_identity(
            &mut store,
            "cfg",
            "abc-123",
            Some("fix-the-tests".into()),
            None,
        );
        let r = &store.sessions["cfg"];
        assert_eq!(r.session_id.as_deref(), Some("abc-123"));
        assert_eq!(r.title.as_deref(), Some("fix-the-tests"));
    }

    #[test]
    fn apply_identity_same_id_registry_miss_keeps_last_known_title() {
        let mut store = AgentsStore::default();
        let t0 = datetime!(2026 - 07 - 01 09:00:00 UTC);
        apply_session_start(&mut store, "cfg", "/repo", "startup", t0);
        apply_identity(
            &mut store,
            "cfg",
            "abc-123",
            Some("fix-the-tests".into()),
            None,
        );
        apply_identity(&mut store, "cfg", "abc-123", None, None);
        assert_eq!(
            store.sessions["cfg"].title.as_deref(),
            Some("fix-the-tests")
        );
    }

    #[test]
    fn apply_identity_new_id_resets_a_stale_title() {
        let mut store = AgentsStore::default();
        let t0 = datetime!(2026 - 07 - 01 09:00:00 UTC);
        apply_session_start(&mut store, "cfg", "/repo", "startup", t0);
        apply_identity(
            &mut store,
            "cfg",
            "abc-123",
            Some("fix-the-tests".into()),
            None,
        );
        apply_identity(&mut store, "cfg", "def-456", None, None);
        let r = &store.sessions["cfg"];
        assert_eq!(r.session_id.as_deref(), Some("def-456"));
        assert_eq!(r.title, None);
    }

    #[test]
    fn apply_identity_records_the_transcript_path() {
        let mut store = AgentsStore::default();
        let t0 = datetime!(2026 - 07 - 01 09:00:00 UTC);
        apply_session_start(&mut store, "cfg", "/repo", "startup", t0);
        apply_identity(
            &mut store,
            "cfg",
            "abc-123",
            None,
            Some("/home/u/.claude/projects/-repo/abc-123.jsonl".into()),
        );
        assert_eq!(
            store.sessions["cfg"].transcript_path.as_deref(),
            Some("/home/u/.claude/projects/-repo/abc-123.jsonl")
        );
    }

    #[test]
    fn apply_identity_new_id_resets_a_stale_transcript_path() {
        let mut store = AgentsStore::default();
        let t0 = datetime!(2026 - 07 - 01 09:00:00 UTC);
        apply_session_start(&mut store, "cfg", "/repo", "startup", t0);
        apply_identity(
            &mut store,
            "cfg",
            "abc-123",
            None,
            Some("/p/abc-123.jsonl".into()),
        );
        apply_identity(&mut store, "cfg", "def-456", None, None);
        assert_eq!(store.sessions["cfg"].transcript_path, None);
    }

    #[test]
    fn apply_identity_same_id_payload_miss_keeps_the_transcript_path() {
        let mut store = AgentsStore::default();
        let t0 = datetime!(2026 - 07 - 01 09:00:00 UTC);
        apply_session_start(&mut store, "cfg", "/repo", "startup", t0);
        apply_identity(
            &mut store,
            "cfg",
            "abc-123",
            None,
            Some("/p/abc-123.jsonl".into()),
        );
        apply_identity(&mut store, "cfg", "abc-123", None, None);
        assert_eq!(
            store.sessions["cfg"].transcript_path.as_deref(),
            Some("/p/abc-123.jsonl")
        );
    }

    #[test]
    fn apply_identity_on_unknown_session_is_a_no_op() {
        let mut store = AgentsStore::default();
        apply_identity(&mut store, "ghost", "abc-123", Some("t".into()), None);
        assert!(store.sessions.is_empty());
    }

    #[test]
    fn stop_on_unknown_session_is_a_no_op() {
        let mut store = AgentsStore::default();
        apply_stop(&mut store, "ghost", datetime!(2026 - 07 - 01 09:00:00 UTC));
        assert!(store.sessions.is_empty());
    }

    #[test]
    fn session_end_marks_ended_with_timestamp() {
        let mut store = AgentsStore::default();
        let t0 = datetime!(2026 - 07 - 01 09:00:00 UTC);
        apply_session_start(&mut store, "cfg", "/repo", "startup", t0);
        let t1 = datetime!(2026 - 07 - 01 09:30:00 UTC);
        apply_session_end(&mut store, "cfg", t1);
        let r = store.sessions.get("cfg").unwrap();
        assert_eq!(r.status, AgentStatus::Ended);
        assert_eq!(r.ended_at.as_deref(), Some("2026-07-01T09:30:00Z"));
    }

    #[test]
    fn reconcile_ends_running_sessions_missing_from_live_list() {
        let mut store = AgentsStore::default();
        let t0 = datetime!(2026 - 07 - 01 09:00:00 UTC);
        apply_session_start(&mut store, "cfg", "/repo", "startup", t0);
        apply_session_start(&mut store, "self", "/repo2", "startup", t0);
        let t1 = datetime!(2026 - 07 - 01 09:10:00 UTC);
        let changed = reconcile_with_live(&mut store, &["self".to_string()], t1);
        assert!(changed);
        assert_eq!(store.sessions["cfg"].status, AgentStatus::Ended);
        assert_eq!(store.sessions["self"].status, AgentStatus::Running);
    }

    #[test]
    fn reconcile_is_a_no_op_when_nothing_changed() {
        let mut store = AgentsStore::default();
        let t0 = datetime!(2026 - 07 - 01 09:00:00 UTC);
        apply_session_start(&mut store, "cfg", "/repo", "startup", t0);
        let changed = reconcile_with_live(&mut store, &["cfg".to_string()], t0);
        assert!(!changed);
        assert_eq!(store.sessions["cfg"].status, AgentStatus::Running);
    }

    #[test]
    fn prune_ended_drops_records_past_retention() {
        let mut store = AgentsStore::default();
        let t0 = datetime!(2026 - 06 - 20 09:00:00 UTC);
        apply_session_start(&mut store, "old", "/repo", "startup", t0);
        apply_session_end(&mut store, "old", t0);
        let t1 = datetime!(2026 - 07 - 01 09:00:00 UTC);
        apply_session_start(&mut store, "recent", "/repo", "startup", t1);
        apply_session_end(&mut store, "recent", t1);
        let now = datetime!(2026 - 07 - 01 09:00:01 UTC);
        let changed = prune_ended(&mut store, now, Duration::days(7));
        assert!(changed);
        assert!(!store.sessions.contains_key("old"));
        assert!(store.sessions.contains_key("recent"));
    }

    #[test]
    fn prune_ended_keeps_running_sessions_regardless_of_age() {
        let mut store = AgentsStore::default();
        let t0 = datetime!(2026 - 01 - 01 09:00:00 UTC);
        apply_session_start(&mut store, "cfg", "/repo", "startup", t0);
        let now = datetime!(2026 - 07 - 01 09:00:00 UTC);
        let changed = prune_ended(&mut store, now, Duration::days(7));
        assert!(!changed);
        assert!(store.sessions.contains_key("cfg"));
    }

    #[test]
    fn status_serializes_snake_case_matching_the_persisted_format() {
        assert_eq!(
            serde_json::to_value(AgentStatus::Running).unwrap(),
            "running"
        );
        assert_eq!(serde_json::to_value(AgentStatus::Ended).unwrap(), "ended");
    }
}
