//! Native Claude transcript probe: from a tracked record, resolve the saved
//! transcript path only when the file currently exists.

use std::path::PathBuf;

use application::ports::TranscriptProbe;
use domain::tracking::AgentRecord;

/// The production [`TranscriptProbe`]: the hook-captured path, if that file
/// exists right now.
#[derive(Debug, Clone, Copy, Default)]
pub struct NativeTranscriptProbe;

impl TranscriptProbe for NativeTranscriptProbe {
    fn probe(&self, record: &AgentRecord) -> Option<PathBuf> {
        record
            .transcript_path
            .as_deref()
            .map(PathBuf::from)
            .filter(|path| path.is_file())
    }
}

#[cfg(test)]
mod tests {
    use domain::tracking::AgentStatus;
    use tempfile::tempdir;

    use super::*;

    fn record(path: Option<String>) -> AgentRecord {
        AgentRecord {
            agent: "claude".into(),
            cwd: "/repo".into(),
            started_at: "2026-07-01T09:00:00Z".into(),
            last_seen: "2026-07-01T09:10:00Z".into(),
            turn_count: 3,
            status: AgentStatus::Running,
            ended_at: None,
            session_id: None,
            title: None,
            transcript_path: path,
        }
    }

    #[test]
    fn returns_the_path_only_when_the_file_exists() {
        let dir = tempdir().unwrap();
        let transcript = dir.path().join("abc.jsonl");
        std::fs::write(&transcript, "{}\n").unwrap();

        assert_eq!(
            NativeTranscriptProbe.probe(&record(Some(transcript.to_string_lossy().into_owned()))),
            Some(transcript)
        );
    }

    #[test]
    fn misses_when_the_path_is_absent_or_gone() {
        assert_eq!(NativeTranscriptProbe.probe(&record(None)), None);
        assert_eq!(
            NativeTranscriptProbe.probe(&record(Some("/no/such/transcript.jsonl".into()))),
            None
        );
    }
}
