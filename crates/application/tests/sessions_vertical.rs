use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex},
};

use application::{
    ports::{AgentsRepo, Clock, Mux, TranscriptProbe},
    sessions::{
        list::{GetSessions, GetSessionsHandler},
        resolve::{ResolveSession, ResolveSessionHandler},
    },
};
use cqrsy::Sender;
use domain::{
    sessions::SessionMode,
    tracking::{AgentRecord, AgentStatus, AgentsStore, apply_session_end, apply_session_start},
};
use time::{OffsetDateTime, macros::datetime};
use wire::{AgentStatus as WireAgentStatus, Mode};

#[derive(Clone, Default)]
struct FakeAgentsRepo(Arc<Mutex<AgentsStore>>);

impl FakeAgentsRepo {
    fn seed(&self, store: AgentsStore) {
        *self.0.lock().unwrap() = store;
    }
}

impl AgentsRepo for FakeAgentsRepo {
    fn load(&self) -> AgentsStore {
        self.0.lock().unwrap().clone()
    }

    fn save(&self, store: &AgentsStore) -> anyhow::Result<()> {
        *self.0.lock().unwrap() = store.clone();
        Ok(())
    }

    fn update(&self, mutate: &mut dyn FnMut(&mut AgentsStore)) -> anyhow::Result<AgentsStore> {
        let mut guard = self.0.lock().unwrap();
        mutate(&mut guard);
        Ok(guard.clone())
    }
}

#[derive(Clone)]
struct FixedClock(OffsetDateTime);

impl Clock for FixedClock {
    fn now(&self) -> OffsetDateTime {
        self.0
    }
}

#[derive(Clone, Default)]
struct FakeMux {
    live: Vec<String>,
}

impl FakeMux {
    fn with_live(mut self, live: &[&str]) -> Self {
        self.live = live.iter().map(|name| (*name).to_string()).collect();
        self
    }
}

impl Mux for FakeMux {
    fn list_sessions(&self) -> Vec<String> {
        self.live.clone()
    }
}

#[derive(Clone, Default)]
struct FakeTranscriptProbe {
    existing: HashSet<PathBuf>,
}

impl FakeTranscriptProbe {
    fn with_existing(mut self, path: &str) -> Self {
        self.existing.insert(PathBuf::from(path));
        self
    }
}

impl TranscriptProbe for FakeTranscriptProbe {
    fn probe(&self, record: &AgentRecord) -> Option<PathBuf> {
        let path = record.transcript_path.as_deref().map(PathBuf::from)?;
        self.existing.contains(&path).then_some(path)
    }
}

fn seed_store() -> AgentsStore {
    let mut store = AgentsStore::default();
    apply_session_start(
        &mut store,
        "cfg",
        "/repo",
        "startup",
        datetime!(2026 - 07 - 01 09:00:00 UTC),
    );
    store.sessions.get_mut("cfg").unwrap().turn_count = 3;
    store.sessions.get_mut("cfg").unwrap().transcript_path = Some("/p/cfg.jsonl".into());
    apply_session_start(
        &mut store,
        "gone",
        "/repo-gone",
        "startup",
        datetime!(2026 - 07 - 01 09:00:00 UTC),
    );
    apply_session_start(
        &mut store,
        "old",
        "/repo-old",
        "startup",
        datetime!(2026 - 06 - 20 09:00:00 UTC),
    );
    apply_session_end(&mut store, "old", datetime!(2026 - 06 - 20 09:30:00 UTC));
    store
}

#[test]
fn get_sessions_reconciles_prunes_and_maps_mode_from_the_probe() {
    let repo = FakeAgentsRepo::default();
    repo.seed(seed_store());
    let handler = GetSessionsHandler {
        repo: repo.clone(),
        mux: FakeMux::default().with_live(&["cfg"]),
        probe: FakeTranscriptProbe::default().with_existing("/p/cfg.jsonl"),
        clock: FixedClock(datetime!(2026 - 07 - 10 09:00:00 UTC)),
    };

    let got = handler.send_now(GetSessions);

    assert_eq!(got.len(), 2);
    assert_eq!(got[0].name, "cfg");
    assert_eq!(got[0].mode, Mode::Rich);
    assert_eq!(got[0].status, Some(WireAgentStatus::Running));
    assert_eq!(got[1].name, "gone");
    assert_eq!(got[1].mode, Mode::Terminal);
    assert_eq!(got[1].status, Some(WireAgentStatus::Ended));

    let persisted = repo.load();
    assert!(!persisted.sessions.contains_key("old"));
    assert_eq!(persisted.sessions["gone"].status, AgentStatus::Ended);
}

#[test]
fn resolve_session_returns_rich_tracked_only_or_unknown() {
    let repo = FakeAgentsRepo::default();
    let mut store = AgentsStore {
        version: 1,
        sessions: BTreeMap::new(),
    };
    apply_session_start(
        &mut store,
        "rich",
        "/repo",
        "startup",
        datetime!(2026 - 07 - 01 09:00:00 UTC),
    );
    store.sessions.get_mut("rich").unwrap().transcript_path = Some("/p/rich.jsonl".into());
    apply_session_start(
        &mut store,
        "tracked",
        "/repo",
        "startup",
        datetime!(2026 - 07 - 01 09:00:00 UTC),
    );
    repo.seed(store);

    let handler = ResolveSessionHandler {
        repo: repo.clone(),
        probe: FakeTranscriptProbe::default().with_existing("/p/rich.jsonl"),
    };

    assert_eq!(
        handler.send_now(ResolveSession {
            name: "rich".into()
        }),
        SessionMode::Rich(PathBuf::from("/p/rich.jsonl"))
    );
    assert!(matches!(
        handler.send_now(ResolveSession {
            name: "tracked".into()
        }),
        SessionMode::TrackedOnly(_)
    ));
    assert_eq!(
        handler.send_now(ResolveSession {
            name: "ghost".into()
        }),
        SessionMode::Unknown
    );
}
