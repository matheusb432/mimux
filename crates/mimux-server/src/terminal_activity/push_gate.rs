use std::collections::HashSet;

use mimux_models::{PushTarget, PushTargets, SessionName};

#[derive(Debug, Default)]
pub(super) struct AttentionPushGate {
    outstanding: HashSet<SessionName>,
}

impl AttentionPushGate {
    pub(super) fn admit<'a>(
        &mut self,
        session: &SessionName,
        targets: &'a PushTargets,
        viewed: impl IntoIterator<Item = &'a SessionName>,
    ) -> Option<&'a PushTarget> {
        let project = targets.project_for_session(session)?;
        if viewed.into_iter().any(|name| name == session) || self.outstanding.contains(session) {
            return None;
        }
        self.outstanding.insert(session.clone());
        Some(project)
    }

    pub(super) fn viewed<'a>(&mut self, sessions: impl IntoIterator<Item = &'a SessionName>) {
        for session in sessions {
            self.outstanding.remove(session);
        }
    }

    pub(super) fn forget(&mut self, session: &SessionName) {
        self.outstanding.remove(session);
    }

    pub(super) fn clear(&mut self) {
        self.outstanding.clear();
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{ProjectMuxSessionName, ProjectName};

    use super::*;

    fn session(name: &str) -> SessionName {
        SessionName::try_new(name.to_owned()).unwrap()
    }

    fn targets() -> PushTargets {
        PushTargets::new(
            vec![PushTarget::new(
                ProjectName::try_new("Work".to_owned()).unwrap(),
                ProjectMuxSessionName::try_new("work".to_owned()).unwrap(),
            )],
            Vec::new(),
        )
    }

    #[test]
    fn pushes_once_per_unviewed_stretch_for_target_sessions_only() {
        let targets = targets();
        let mut gate = AttentionPushGate::default();
        let work = session("work");
        assert!(gate.admit(&session("other"), &targets, []).is_none());
        assert!(gate.admit(&work, &targets, [&session("work-1")]).is_some());
        assert!(gate.admit(&work, &targets, []).is_none());
        gate.viewed([&work]);
        assert!(gate.admit(&work, &targets, []).is_some());
        gate.forget(&work);
        assert!(gate.admit(&work, &targets, [&work]).is_none());
        assert!(gate.admit(&work, &targets, []).is_some());
        gate.clear();
        assert!(gate.admit(&work, &targets, []).is_some());
    }
}
