//! `Stop` hook: fires each turn — bump the tracked record's turn count and
//! refresh its Claude identity.

use domain::tracking::{RETENTION, apply_stop, prune_ended};

use super::{
    TrackingError,
    identity::{HookIdentity, refresh_identity},
};
use crate::ports::{AgentsRepo, Clock, TitleRegistry};

/// Records a Claude `Stop` (end of an assistant turn). No-op for a session
/// with no tracked record (see [`apply_stop`]).
#[derive(Debug)]
pub struct RecordStop {
    pub session: String,
    pub identity: HookIdentity,
}

/// Handles [`RecordStop`] over the tracked-agents store.
#[cqrsy::handler(command)]
pub fn handle(
    repo: &impl AgentsRepo,
    registry: &impl TitleRegistry,
    clock: &impl Clock,
    cmd: RecordStop,
) -> Result<(), TrackingError> {
    let now = clock.now();
    let title = cmd
        .identity
        .session_id
        .as_deref()
        .and_then(|id| registry.title_for(id));
    repo.update(&mut |store| {
        apply_stop(store, &cmd.session, now);
        refresh_identity(store, &cmd.session, &cmd.identity, title.clone());
        prune_ended(store, now, RETENTION);
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use cqrsy::Sender;
    use time::macros::datetime;

    use super::*;
    use crate::{
        ports::AgentsRepo,
        testing::{FakeAgentsRepo, FakeTitleRegistry, FixedClock},
        tracking::{
            identity::HookIdentity,
            record_start::{RecordSessionStart, RecordSessionStartHandler},
        },
    };

    const T0: time::OffsetDateTime = datetime!(2026 - 07 - 01 09:00:00 UTC);

    fn stop_handler(
        repo: FakeAgentsRepo,
        registry: FakeTitleRegistry,
    ) -> RecordStopHandler<FakeAgentsRepo, FakeTitleRegistry, FixedClock> {
        RecordStopHandler {
            repo,
            registry,
            clock: FixedClock(T0),
        }
    }

    fn seed_start(repo: &FakeAgentsRepo) {
        RecordSessionStartHandler {
            repo: repo.clone(),
            registry: FakeTitleRegistry::default(),
            clock: FixedClock(T0),
        }
        .send_now(RecordSessionStart {
            session: "cfg".into(),
            cwd: "/repo".into(),
            source: "startup".into(),
            identity: HookIdentity::default(),
        })
        .unwrap();
    }

    #[test]
    fn bumps_turn_count_on_an_existing_record() {
        let repo = FakeAgentsRepo::default();
        seed_start(&repo);
        stop_handler(repo.clone(), FakeTitleRegistry::default())
            .send_now(RecordStop {
                session: "cfg".into(),
                identity: HookIdentity::default(),
            })
            .unwrap();
        assert_eq!(repo.load().sessions["cfg"].turn_count, 1);
    }

    #[test]
    fn is_a_no_op_for_an_untracked_session() {
        let repo = FakeAgentsRepo::default();
        stop_handler(repo.clone(), FakeTitleRegistry::default())
            .send_now(RecordStop {
                session: "ghost".into(),
                identity: HookIdentity::default(),
            })
            .unwrap();
        assert!(repo.load().sessions.is_empty());
    }

    #[test]
    fn refreshes_the_registry_title_on_stop() {
        let repo = FakeAgentsRepo::default();
        seed_start(&repo);
        let registry = FakeTitleRegistry::default().with("abc-123", "fix-the-tests");
        stop_handler(repo.clone(), registry)
            .send_now(RecordStop {
                session: "cfg".into(),
                identity: HookIdentity {
                    session_id: Some("abc-123".into()),
                    transcript_path: None,
                },
            })
            .unwrap();
        let r = repo.load().sessions.remove("cfg").unwrap();
        assert_eq!(r.session_id.as_deref(), Some("abc-123"));
        assert_eq!(r.title.as_deref(), Some("fix-the-tests"));
    }
}
