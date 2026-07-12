//! The single shared decision behind both the `/sessions` listing and the
//! `?session=` WebSocket connect — so the two can never disagree.

use std::path::PathBuf;

use crate::tracking::AgentRecord;

/// How a named session should be presented, decided from the two facts every
/// call site already has on hand: a hook-fed tracked record, and a transcript
/// path that resolved on disk (Claude's native `.jsonl`). Pure — never touches
/// the filesystem itself; the probe is the `TranscriptProbe` port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionMode {
    /// A transcript exists — always the rich view, regardless of tracking.
    Rich(PathBuf),
    /// Hook-tracked but no transcript found for it anywhere.
    TrackedOnly(AgentRecord),
    /// Neither a tracked record nor a transcript — the session isn't real.
    Unknown,
}

/// Resolve the presentation mode from a tracked record and a probed
/// transcript path.
pub fn resolve_session_mode(
    tracked: Option<&AgentRecord>,
    transcript: Option<PathBuf>,
) -> SessionMode {
    match transcript {
        Some(path) => SessionMode::Rich(path),
        None => match tracked {
            Some(record) => SessionMode::TrackedOnly(record.clone()),
            None => SessionMode::Unknown,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tracking::AgentStatus;

    fn record(status: AgentStatus) -> AgentRecord {
        AgentRecord {
            agent: "claude".into(),
            cwd: "/repo".into(),
            started_at: "2026-07-01T09:00:00Z".into(),
            last_seen: "2026-07-01T09:10:00Z".into(),
            turn_count: 3,
            status,
            ended_at: None,
            session_id: None,
            title: None,
            transcript_path: None,
        }
    }

    #[test]
    fn rich_when_transcript_and_record_both_resolve() {
        let r = record(AgentStatus::Running);
        let path = PathBuf::from("/home/u/.claude/projects/-repo/abc.jsonl");
        assert_eq!(
            resolve_session_mode(Some(&r), Some(path.clone())),
            SessionMode::Rich(path)
        );
    }

    #[test]
    fn rich_when_only_the_transcript_resolves() {
        let path = PathBuf::from("/home/u/.claude/projects/-repo/abc.jsonl");
        assert_eq!(
            resolve_session_mode(None, Some(path.clone())),
            SessionMode::Rich(path)
        );
    }

    #[test]
    fn tracked_only_when_only_the_record_resolves() {
        let r = record(AgentStatus::Running);
        assert_eq!(
            resolve_session_mode(Some(&r), None),
            SessionMode::TrackedOnly(r)
        );
    }

    #[test]
    fn unknown_when_neither_resolves() {
        assert_eq!(resolve_session_mode(None, None), SessionMode::Unknown);
    }
}
