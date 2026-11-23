use super::SessionCompanion;

/// The terminal a stream's attachment shows: its session's own, or one of the session's
/// companions, on lifecycles whose attachments keep them.
///
/// An attachment starts on its session's own terminal.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AttachedTerminal {
    #[default]
    Session,
    Companion(SessionCompanion),
}

impl AttachedTerminal {
    pub const SCRATCH: Self = Self::Companion(SessionCompanion::Scratch);

    /// The terminal Alt+w shows next: the scratch from the session, and the session from any
    /// companion.
    #[must_use]
    pub const fn toggled(self) -> Self {
        match self {
            Self::Session => Self::SCRATCH,
            Self::Companion(_) => Self::Session,
        }
    }

    #[must_use]
    pub const fn companion(self) -> Option<SessionCompanion> {
        match self {
            Self::Session => None,
            Self::Companion(companion) => Some(companion),
        }
    }
}
