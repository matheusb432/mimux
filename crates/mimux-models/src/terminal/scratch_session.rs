//! Sessions outside every project that clients start for ad-hoc work, named after a base the way
//! project sessions are: `<base>`, then `<base>-1`, `<base>-2`, and so on.

use thiserror::Error;

use super::SessionName;
use crate::ProjectSessionIndex;

/// The prefix of the tmux scratch companions that each session `<name>` may have as
/// `scratch-<name>`; scratch session names stay out of it.
const COMPANION_PREFIX: &str = "scratch-";

/// The base of a family of scratch session names, which never reach into the
/// `scratch-<name>` companion namespace.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ScratchSessionBase(SessionName);

impl ScratchSessionBase {
    pub fn try_new(base: SessionName) -> Result<Self, ScratchSessionBaseError> {
        let companion_prefix = COMPANION_PREFIX.trim_end_matches('-');
        if base.as_ref() == companion_prefix || base.as_ref().starts_with(COMPANION_PREFIX) {
            return Err(ScratchSessionBaseError);
        }
        Ok(Self(base))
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

impl std::fmt::Display for ScratchSessionBase {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

#[derive(Debug, Error)]
#[error(
    "a scratch session base cannot be `scratch` or start with `scratch-`, which tmux scratch companions use"
)]
pub struct ScratchSessionBaseError;

#[cfg(test)]
mod tests {
    use super::*;

    fn session(name: &str) -> SessionName {
        SessionName::try_new(name.to_owned()).unwrap()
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
}
