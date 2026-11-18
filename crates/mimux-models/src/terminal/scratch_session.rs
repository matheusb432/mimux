//! Sessions outside every project that clients start for ad-hoc work, named after a base the way
//! project sessions are: `<base>`, then `<base>-1`, `<base>-2`, and so on.

use thiserror::Error;

use super::SessionName;
use crate::{ProjectMuxSessionName, ProjectSessionIndex, find_project_session_owner};

/// The prefix of the scratch companions that each session `<name>` may have as `scratch-<name>`;
/// scratch session names stay out of it.
const COMPANION_PREFIX: &str = "scratch-";

/// The base of a family of scratch session names, which stay out of the `scratch-<name>`
/// companion namespace.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ScratchSessionBase(SessionName);

impl ScratchSessionBase {
    pub fn try_new(base: SessionName) -> Result<Self, ScratchSessionBaseError> {
        if Self::is_companion(&base) {
            return Err(ScratchSessionBaseError);
        }
        Ok(Self(base))
    }

    /// The base `name`, or `name-<project>` for a project's family beside the project's own
    /// sessions. Callers pass a fixed `name` of session-name characters other than `scratch`, which
    /// keeps every such base outside the companion namespace.
    pub(crate) fn from_fixed_name(
        name: &'static str,
        project: Option<&ProjectMuxSessionName>,
    ) -> Self {
        Self(SessionName::from_fixed_name(name, project))
    }

    /// Whether `session` lies in the namespace of the `scratch-<name>` companions, which belong to
    /// the sessions they accompany rather than standing on their own.
    #[must_use]
    pub fn is_companion(session: &SessionName) -> bool {
        let companion_prefix = COMPANION_PREFIX.trim_end_matches('-');
        session.as_ref() == companion_prefix || session.as_ref().starts_with(COMPANION_PREFIX)
    }

    #[must_use]
    pub const fn as_session_name(&self) -> &SessionName {
        &self.0
    }

    /// The base's session names in the order a new session takes them: the base itself, then
    /// each index from 1.
    pub fn session_names(&self) -> impl Iterator<Item = SessionName> + '_ {
        std::iter::once(self.0.clone())
            .chain((1..=u32::MAX).map(|index| SessionName::from_scratch_suffix(&self.0, index)))
    }

    /// Returns up to `count` of the base's names, in the order a new session takes them, that
    /// `live` does not run and that no project in `projects` owns.
    pub fn free_session_names<P>(
        &self,
        projects: &[P],
        canonical_name: impl Fn(&P) -> &ProjectMuxSessionName,
        live: &[SessionName],
        count: usize,
    ) -> Vec<SessionName> {
        // Each running session and each project takes at most one name of a base no project owns.
        let names_max = live.len() + projects.len() + count;
        self.session_names()
            .take(names_max)
            .filter(|name| {
                !live.contains(name)
                    && find_project_session_owner(projects, name, &canonical_name).is_none()
            })
            .take(count)
            .collect()
    }

    /// The family `session` belongs to: `session` without its index suffix, or `session` itself
    /// without one, unless that is in the companion namespace.
    #[must_use]
    pub fn family_of(session: &SessionName) -> Option<Self> {
        let base = session
            .as_ref()
            .rsplit_once('-')
            .filter(|(_, suffix)| ProjectSessionIndex::parse_suffix(suffix).is_some())
            .and_then(|(base, _)| SessionName::try_new(base.to_owned()).ok())
            .unwrap_or_else(|| session.clone());
        Self::try_new(base).ok()
    }

    /// Whether `session` is the base or one of its indexed names.
    #[must_use]
    pub fn names(&self, session: &SessionName) -> bool {
        let Some(rest) = session.as_ref().strip_prefix(self.0.as_ref()) else {
            return false;
        };
        rest.is_empty()
            || rest
                .strip_prefix('-')
                .and_then(ProjectSessionIndex::parse_suffix)
                .is_some()
    }
}

/// The scratch companion `scratch-<session>` that Alt+w shows in place of `session`, or none when
/// `session` is itself a companion.
#[must_use]
pub fn scratch_companion_name(session: &SessionName) -> Option<SessionName> {
    if ScratchSessionBase::is_companion(session) {
        return None;
    }
    Some(SessionName::from_companion_prefix(
        COMPANION_PREFIX,
        session,
    ))
}

/// The session `companion` accompanies as its `scratch-<session>`, or none when `companion` is no
/// session's scratch companion.
#[must_use]
pub fn scratch_companion_base_name(companion: &SessionName) -> Option<SessionName> {
    let base = companion.as_ref().strip_prefix(COMPANION_PREFIX)?;
    let base = SessionName::try_new(base.to_owned()).ok()?;
    (!ScratchSessionBase::is_companion(&base)).then_some(base)
}

impl std::fmt::Display for ScratchSessionBase {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

#[derive(Debug, Error)]
#[error(
    "a scratch session base cannot be `scratch` or start with `scratch-`, which scratch companions use"
)]
pub struct ScratchSessionBaseError;

#[cfg(test)]
mod tests {
    use super::*;

    fn session(name: &str) -> SessionName {
        SessionName::try_new(name.to_owned()).unwrap()
    }

    #[test]
    fn a_sessions_companion_is_its_name_after_the_companion_prefix() {
        assert_eq!(
            scratch_companion_name(&session("mimux-2")),
            Some(session("scratch-mimux-2"))
        );
        for companion in ["scratch", "scratch-mimux"] {
            assert_eq!(
                scratch_companion_name(&session(companion)),
                None,
                "{companion}"
            );
        }
    }

    #[test]
    fn a_companion_belongs_to_the_session_after_its_prefix() {
        for session_name in ["mimux-2", "work"] {
            let companion = scratch_companion_name(&session(session_name)).unwrap();
            assert_eq!(
                scratch_companion_base_name(&companion),
                Some(session(session_name))
            );
        }
        for name in [
            "scratch",
            "scratch-",
            "scratch-scratch-work",
            "work",
            "my-scratch-work",
        ] {
            assert_eq!(scratch_companion_base_name(&session(name)), None, "{name}");
        }
    }

    #[test]
    fn bases_stay_out_of_the_companion_namespace() {
        for base in ["scratch", "scratch-work"] {
            assert!(
                ScratchSessionBase::try_new(session(base)).is_err(),
                "{base}"
            );
        }
        for base in ["quake", "scratchpad", "my-scratch"] {
            assert!(ScratchSessionBase::try_new(session(base)).is_ok(), "{base}");
        }
    }

    #[test]
    fn names_start_at_the_base_and_count_up_like_project_sessions() {
        let base = ScratchSessionBase::try_new(session("quake")).unwrap();
        let names: Vec<_> = base.session_names().take(3).collect();
        assert_eq!(
            names,
            [session("quake"), session("quake-1"), session("quake-2")]
        );
        for name in ["quake", "quake-1", "quake-12"] {
            assert!(base.names(&session(name)), "{name}");
        }
        for name in [
            "quake-0",
            "quake-01",
            "quake-",
            "quakes",
            "quake-1-1",
            "other",
        ] {
            assert!(!base.names(&session(name)), "{name}");
        }
    }

    #[test]
    fn free_names_skip_running_sessions_and_names_projects_own() {
        let base = ScratchSessionBase::try_new(session("quake")).unwrap();
        let projects = [ProjectMuxSessionName::try_new("quake-1".to_owned()).unwrap()];
        let live = [session("quake"), session("quake-3")];
        assert_eq!(
            base.free_session_names(&projects, |project| project, &live, 2),
            [session("quake-2"), session("quake-4")]
        );
        assert_eq!(
            base.free_session_names(&projects, |project| project, &live, 0),
            Vec::<SessionName>::new()
        );
    }

    #[test]
    fn a_session_belongs_to_the_family_of_its_name_without_its_index() {
        let family =
            |name: &str| ScratchSessionBase::family_of(&session(name)).map(|base| base.to_string());
        assert_eq!(family("quake-2").as_deref(), Some("quake"));
        assert_eq!(family("sketch").as_deref(), Some("sketch"));
        assert_eq!(family("sketch-01").as_deref(), Some("sketch-01"));
        assert_eq!(family("scratch-work"), None);
        assert_eq!(family("scratch-1"), None);
    }
}
