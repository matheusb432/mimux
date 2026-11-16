/// The terminal a stream's attachment shows: its session's own, or the session's scratch
/// companion, which Alt+w toggles on lifecycles whose attachments keep one.
///
/// An attachment starts on its session's own terminal.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AttachedTerminal {
    #[default]
    Session,
    Scratch,
}

impl AttachedTerminal {
    /// The other terminal, which Alt+w shows next.
    #[must_use]
    pub const fn toggled(self) -> Self {
        match self {
            Self::Session => Self::Scratch,
            Self::Scratch => Self::Session,
        }
    }
}
