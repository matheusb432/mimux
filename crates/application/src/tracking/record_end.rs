//! `SessionEnd` hook: the session's multiplexer pane is closing — mark the
//! tracked record ended (and refresh its identity one last time).

use domain::tracking::{RETENTION, apply_session_end, prune_ended};

use super::{
    TrackingError,
    identity::{HookIdentity, refresh_identity},
};
use crate::ports::{AgentsRepo, Clock, TitleRegistry};

/// Records a Claude `SessionEnd`. No-op for an unknown session (see
/// [`apply_session_end`]).
#[derive(Debug)]
pub struct RecordSessionEnd {
    pub session: String,
    pub identity: HookIdentity,
}

/// Handles [`RecordSessionEnd`] over the tracked-agents store.
#[cqrsy::handler(command)]
pub fn handle(
    repo: &impl AgentsRepo,
    registry: &impl TitleRegistry,
    clock: &impl Clock,
    cmd: RecordSessionEnd,
) -> Result<(), TrackingError> {
    let now = clock.now();
    let title = cmd
        .identity
        .session_id
        .as_deref()
        .and_then(|id| registry.title_for(id));
    repo.update(&mut |store| {
        apply_session_end(store, &cmd.session, now);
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
        tracking::{
            identity::HookIdentity,
            record_start::{RecordSessionStart, RecordSessionStartHandler},
        },
    };

    const T0: time::OffsetDateTime = datetime!(2026 - 07 - 01 09:00:00 UTC);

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
    fn marks_the_record_ended() {
        let repo = FakeAgentsRepo::default();
        seed_start(&repo);
        RecordSessionEndHandler {
            repo: repo.clone(),
            registry: FakeTitleRegistry::default(),
            clock: FixedClock(T0),
        }
        .send_now(RecordSessionEnd {
            session: "cfg".into(),
            identity: HookIdentity::default(),
        })
        .unwrap();
        assert_eq!(repo.load().sessions["cfg"].status, AgentStatus::Ended);
    }
}
