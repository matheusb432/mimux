//! `GET /sessions`: self-heal the tracked store against the live multiplexer
//! session list, prune expired ended sessions, and map the surviving records
//! into the shared wire payload.

use domain::{
    sessions::{SessionMode, resolve_session_mode},
    tracking::{AgentRecord, AgentStatus, RETENTION, prune_ended, reconcile_with_live},
};
use wire::{Mode, SessionInfo};

use crate::ports::{AgentsRepo, Clock, Mux, TranscriptProbe};

/// Lists the tracked sessions after the same reconcile+prune cleanup the old
/// `/sessions` endpoint performed inline.
#[derive(Debug)]
pub struct GetSessions;

/// Handles [`GetSessions`]: reconcile against the live multiplexer list, prune
/// expired ended sessions, and map the survivors into the wire payload.
#[cqrsy::handler(query, infallible)]
pub fn handle(
    repo: &impl AgentsRepo,
    mux: &impl Mux,
    probe: &impl TranscriptProbe,
    clock: &impl Clock,
    _query: GetSessions,
) -> Vec<SessionInfo> {
    let live = mux.list_sessions();
    let now = clock.now();
    let mut tracked = repo.load();
    let reconciled = reconcile_with_live(&mut tracked, &live, now);
    let pruned = prune_ended(&mut tracked, now, RETENTION);
    if reconciled || pruned {
        let _ = repo.save(&tracked);
    }
    sessions_from_tracked(&tracked.sessions, probe)
}

fn sessions_from_tracked(
    tracked: &std::collections::BTreeMap<String, AgentRecord>,
    probe: &impl TranscriptProbe,
) -> Vec<SessionInfo> {
    tracked
        .iter()
        .map(|(name, record)| SessionInfo {
            name: name.clone(),
            mode: wire_mode(record, probe),
            agent: Some(record.agent.clone()),
            cwd: Some(record.cwd.clone()),
            turn_count: Some(record.turn_count),
            last_seen: Some(record.last_seen.clone()),
            status: Some(wire_status(record.status)),
            session_id: record.session_id.clone(),
            title: record.title.clone(),
        })
        .collect()
}

fn wire_mode(record: &AgentRecord, probe: &impl TranscriptProbe) -> Mode {
    match resolve_session_mode(Some(record), probe.probe(record)) {
        SessionMode::Rich(_) => Mode::Rich,
        SessionMode::TrackedOnly(_) | SessionMode::Unknown => Mode::Terminal,
    }
}

fn wire_status(status: AgentStatus) -> wire::AgentStatus {
    match status {
        AgentStatus::Running => wire::AgentStatus::Running,
        AgentStatus::Ended => wire::AgentStatus::Ended,
    }
}

#[cfg(test)]
mod tests {
    use cqrsy::Sender;
    use time::macros::datetime;

    use super::*;
    use crate::{
        ports::AgentsRepo,
        testing::{FakeAgentsRepo, FakeMux, FakeTranscriptProbe, FixedClock},
    };

    fn handler(
        repo: FakeAgentsRepo,
        mux: FakeMux,
        probe: FakeTranscriptProbe,
    ) -> GetSessionsHandler<FakeAgentsRepo, FakeMux, FakeTranscriptProbe, FixedClock> {
        GetSessionsHandler {
            repo,
            mux,
            probe,
            clock: FixedClock(datetime!(2026 - 07 - 10 09:00:00 UTC)),
        }
    }

    #[test]
    fn lists_rich_and_terminal_sessions_from_the_tracked_store() {
        let repo = FakeAgentsRepo::default();
        repo.update(&mut |store| {
            domain::tracking::apply_session_start(
                store,
                "cfg",
                "/repo",
                "startup",
                datetime!(2026 - 07 - 01 09:00:00 UTC),
            );
            let record = store.sessions.get_mut("cfg").unwrap();
            record.turn_count = 3;
            record.transcript_path = Some("/p/cfg.jsonl".into());
            record.title = Some("fix-the-tests".into());
        })
        .unwrap();

        let got = handler(
            repo,
            FakeMux::default().with_live(&["cfg"]),
            FakeTranscriptProbe::default().with_existing("/p/cfg.jsonl"),
        )
        .send_now(GetSessions);

        assert_eq!(got.len(), 1);
        assert_eq!(got[0].name, "cfg");
        assert_eq!(got[0].mode, Mode::Rich);
        assert_eq!(got[0].turn_count, Some(3));
        assert_eq!(got[0].title.as_deref(), Some("fix-the-tests"));
    }

    #[test]
    fn reconciles_missing_live_sessions_and_prunes_expired_ended_ones() {
        let repo = FakeAgentsRepo::default();
        repo.update(&mut |store| {
            domain::tracking::apply_session_start(
                store,
                "cfg",
                "/repo",
                "startup",
                datetime!(2026 - 07 - 01 09:00:00 UTC),
            );
            domain::tracking::apply_session_start(
                store,
                "gone",
                "/repo-gone",
                "startup",
                datetime!(2026 - 07 - 01 09:00:00 UTC),
            );
            domain::tracking::apply_session_start(
                store,
                "old",
                "/repo-old",
                "startup",
                datetime!(2026 - 06 - 20 09:00:00 UTC),
            );
            domain::tracking::apply_session_end(
                store,
                "old",
                datetime!(2026 - 06 - 20 09:30:00 UTC),
            );
        })
        .unwrap();

        let got = handler(
            repo.clone(),
            FakeMux::default().with_live(&["cfg"]),
            FakeTranscriptProbe::default(),
        )
        .send_now(GetSessions);

        assert_eq!(got.len(), 2);
        assert_eq!(got[0].name, "cfg");
        assert_eq!(got[1].name, "gone");
        assert_eq!(got[1].status, Some(wire::AgentStatus::Ended));

        let persisted = repo.load();
        assert!(!persisted.sessions.contains_key("old"));
        assert_eq!(persisted.sessions["gone"].status, AgentStatus::Ended);
    }
}
