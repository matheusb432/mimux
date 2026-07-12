//! `?session=<name>` resolution: the one shared mode decision behind the
//! Summary list and WebSocket connect path.

use domain::sessions::{SessionMode, resolve_session_mode};

use crate::ports::{AgentsRepo, TranscriptProbe};

/// Resolve one named session to the mode the server should present.
#[derive(Debug)]
pub struct ResolveSession {
    pub name: String,
}

/// Handles [`ResolveSession`] over the tracked store and transcript probe.
#[cqrsy::handler(query, infallible)]
pub fn handle(
    repo: &impl AgentsRepo,
    probe: &impl TranscriptProbe,
    query: ResolveSession,
) -> SessionMode {
    let tracked = repo.load();
    let record = tracked.sessions.get(&query.name).cloned();
    resolve_session_mode(
        record.as_ref(),
        record.as_ref().and_then(|record| probe.probe(record)),
    )
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use cqrsy::Sender;
    use time::macros::datetime;

    use super::*;
    use crate::testing::{FakeAgentsRepo, FakeTranscriptProbe};

    fn handler(
        repo: FakeAgentsRepo,
        probe: FakeTranscriptProbe,
    ) -> ResolveSessionHandler<FakeAgentsRepo, FakeTranscriptProbe> {
        ResolveSessionHandler { repo, probe }
    }

    #[test]
    fn resolves_a_transcript_backed_session_as_rich() {
        let repo = FakeAgentsRepo::default();
        repo.update(&mut |store| {
            domain::tracking::apply_session_start(
                store,
                "cfg",
                "/repo",
                "startup",
                datetime!(2026 - 07 - 01 09:00:00 UTC),
            );
            store.sessions.get_mut("cfg").unwrap().transcript_path = Some("/p/cfg.jsonl".into());
        })
        .unwrap();

        let got = handler(
            repo,
            FakeTranscriptProbe::default().with_existing("/p/cfg.jsonl"),
        )
        .send_now(ResolveSession { name: "cfg".into() });

        assert_eq!(got, SessionMode::Rich(PathBuf::from("/p/cfg.jsonl")));
    }

    #[test]
    fn resolves_a_tracked_session_without_a_transcript_as_tracked_only() {
        let repo = FakeAgentsRepo::default();
        repo.update(&mut |store| {
            domain::tracking::apply_session_start(
                store,
                "cfg",
                "/repo",
                "startup",
                datetime!(2026 - 07 - 01 09:00:00 UTC),
            );
        })
        .unwrap();

        let got = handler(repo, FakeTranscriptProbe::default())
            .send_now(ResolveSession { name: "cfg".into() });

        assert!(matches!(got, SessionMode::TrackedOnly(_)));
    }

    #[test]
    fn resolves_an_unknown_session_as_unknown() {
        let got = handler(FakeAgentsRepo::default(), FakeTranscriptProbe::default()).send_now(
            ResolveSession {
                name: "ghost".into(),
            },
        );

        assert_eq!(got, SessionMode::Unknown);
    }
}
