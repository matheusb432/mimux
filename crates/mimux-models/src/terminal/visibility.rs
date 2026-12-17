/// The viewer opening a terminal. A visible phone sets the shared herdr-core grid.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TerminalViewer {
    pub visibility: TerminalVisibility,
    pub phone: bool,
}

/// Whether a terminal attachment's viewer is showing it.
///
/// A hidden attachment stops sizing windows it shares with other clients, so they keep their
/// own size while it remains connected.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalVisibility {
    Shown,
    Hidden,
}

/// What a terminal attachment's viewer shows of it, and whether it still takes its output.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalView {
    Shown,
    /// Out of view, still taking output, as a tab behind another one.
    Hidden,
    /// Out of view and taking no output until shown, as every terminal of a page in the
    /// background. An attachment that can repaint its screen stops its output meanwhile and
    /// repaints once the view changes.
    Withheld,
}

impl TerminalView {
    #[must_use]
    pub const fn visibility(self) -> TerminalVisibility {
        match self {
            Self::Shown => TerminalVisibility::Shown,
            Self::Hidden | Self::Withheld => TerminalVisibility::Hidden,
        }
    }
}

impl From<TerminalVisibility> for TerminalView {
    fn from(visibility: TerminalVisibility) -> Self {
        match visibility {
            TerminalVisibility::Shown => Self::Shown,
            TerminalVisibility::Hidden => Self::Hidden,
        }
    }
}
