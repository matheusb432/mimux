//! `SessionStart` hook: begin or refresh a tracked run for a multiplexer session.

use domain::tracking::{RETENTION, apply_session_start, prune_ended};

use super::{
    TrackingError,
    identity::{HookIdentity, refresh_identity},
};
use crate::ports::{AgentsRepo, Clock, TitleRegistry};

/// Records a Claude `SessionStart`. `startup`/`clear` begin a fresh run;
/// `resume`/`compact` refresh `cwd`/`last_seen` in place (see
/// [`apply_session_start`]).
#[derive(Debug)]
pub struct RecordSessionStart {
    pub session: String,
    pub cwd: String,
    pub source: String,
    pub identity: HookIdentity,
}

/// Handles [`RecordSessionStart`] over the tracked-agents store.
#[cqrsy::handler(command)]
pub fn handle(
    repo: &impl AgentsRepo,
    registry: &impl TitleRegistry,
    clock: &impl Clock,
    cmd: RecordSessionStart,
) -> Result<(), TrackingError> {
    let now = clock.now();
    // Resolve the title outside the store lock — the registry read is I/O
    // and the `update` closure must stay pure.
    let title = cmd
        .identity
        .session_id
        .as_deref()
        .and_then(|id| registry.title_for(id));
    repo.update(&mut |store| {
        apply_session_start(store, &cmd.session, &cmd.cwd, &cmd.source, now);
        refresh_identity(store, &cmd.session, &cmd.identity, title.clone());
        prune_ended(store, now, RETENTION);
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use cqrsy::Sender;
    use domain::tracking::AgentStatus;
    use time::macros::datetime;

    use super::*;
    use crate::{
        ports::AgentsRepo,
        testing::{FakeAgentsRepo, FakeTitleRegistry, FixedClock},
    };

    fn handler(
        repo: FakeAgentsRepo,
        registry: FakeTitleRegistry,
    ) -> RecordSessionStartHandler<FakeAgentsRepo, FakeTitleRegistry, FixedClock> {
        RecordSessionStartHandler {
            repo,
            registry,
            clock: FixedClock(datetime!(2026 - 07 - 01 09:00:00 UTC)),
        }
    }

    #[test]
    fn records_a_running_session_with_its_cwd() {
        let repo = FakeAgentsRepo::default();
        handler(repo.clone(), FakeTitleRegistry::default())
            .send_now(RecordSessionStart {
                session: "cfg".into(),
                cwd: "/home/u/projects/dotfiles".into(),
                source: "startup".into(),
                identity: HookIdentity::default(),
            })
            .unwrap();
        let r = repo.load().sessions.remove("cfg").unwrap();
        assert_eq!(r.cwd, "/home/u/projects/dotfiles");
        assert_eq!(r.status, AgentStatus::Running);
    }

    #[test]
    fn a_fresh_start_prunes_a_stale_ended_record() {
        let repo = FakeAgentsRepo::default();
        let old = datetime!(2026 - 01 - 01 09:00:00 UTC);
        repo.update(&mut |s| {
            domain::tracking::apply_session_start(s, "old", "/repo", "startup", old);
            domain::tracking::apply_session_end(s, "old", old);
        })
        .unwrap();
        handler(repo.clone(), FakeTitleRegistry::default())
            .send_now(RecordSessionStart {
                session: "cfg".into(),
                cwd: "/repo".into(),
                source: "startup".into(),
                identity: HookIdentity::default(),
            })
            .unwrap();
        let store = repo.load();
        assert!(!store.sessions.contains_key("old"));
        assert!(store.sessions.contains_key("cfg"));
    }

    #[test]
    fn captures_the_session_id_and_registry_title() {
        let repo = FakeAgentsRepo::default();
        let registry = FakeTitleRegistry::default().with("abc-123", "fix-the-tests");
        handler(repo.clone(), registry)
            .send_now(RecordSessionStart {
                session: "cfg".into(),
                cwd: "/repo".into(),
                source: "startup".into(),
                identity: HookIdentity {
                    session_id: Some("abc-123".into()),
                    transcript_path: Some("/p/abc-123.jsonl".into()),
                },
            })
            .unwrap();
        let r = repo.load().sessions.remove("cfg").unwrap();
        assert_eq!(r.session_id.as_deref(), Some("abc-123"));
        assert_eq!(r.title.as_deref(), Some("fix-the-tests"));
        assert_eq!(r.transcript_path.as_deref(), Some("/p/abc-123.jsonl"));
    }
}
