//! The session window's tab actions, which its buttons, tab gestures, the palette, and
//! keybindings activate; Ghostty's keybindings bind the keys, so no action has fixed shortcuts
//! besides Enter on a status card.
//!
//! Actions that name a tab take its wire id as a `u64` target.

use gtk4::glib;
use mimux_gui::window_shell::status_card::StatusCardAction;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TabAction {
    /// Shows the session palette, the window's session picker.
    New,
    /// Shows the palette's project editor for the selected profile.
    EditProjects,
    CloseSelected,
    Previous,
    Next,
    Select,
    Close,
    /// Opens a stopped tab's session again.
    Reopen,
    /// Reattaches a disconnected tab's terminal without waiting for its backoff.
    Retry,
}

impl TabAction {
    pub(crate) const ALL: [Self; 9] = [
        Self::New,
        Self::EditProjects,
        Self::CloseSelected,
        Self::Previous,
        Self::Next,
        Self::Select,
        Self::Close,
        Self::Reopen,
        Self::Retry,
    ];

    /// The name widgets activate, in the window's `win` group.
    pub(crate) const fn detailed(self) -> &'static str {
        match self {
            Self::New => "win.new-tab",
            Self::EditProjects => "win.edit-projects",
            Self::CloseSelected => "win.close-selected-tab",
            Self::Previous => "win.previous-tab",
            Self::Next => "win.next-tab",
            Self::Select => "win.select-tab",
            Self::Close => "win.close-tab",
            Self::Reopen => "win.reopen-tab",
            Self::Retry => "win.retry-tab",
        }
    }

    /// The name the window registers.
    pub(crate) fn name(self) -> &'static str {
        self.detailed()
            .strip_prefix("win.")
            .unwrap_or(self.detailed())
    }

    pub(crate) fn parameter_type(self) -> Option<&'static glib::VariantTy> {
        match self {
            Self::Select | Self::Close | Self::Reopen | Self::Retry => {
                Some(glib::VariantTy::UINT64)
            }
            Self::New | Self::EditProjects | Self::CloseSelected | Self::Previous | Self::Next => {
                None
            }
        }
    }
}

impl From<StatusCardAction> for TabAction {
    fn from(action: StatusCardAction) -> Self {
        match action {
            StatusCardAction::Retry => Self::Retry,
            StatusCardAction::Reopen => Self::Reopen,
        }
    }
}
