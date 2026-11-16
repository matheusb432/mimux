//! Ctrl+clicks that open links: tmux opens them itself through its configuration, so its clicks
//! reach the program, while on herdr-core the window opens the link under a Ctrl+click it keeps
//! from the program, as tmux's `C-MouseUp1Pane` binding does.

use mimux_models::TerminalMultiplexer;
use mimux_terminal_engine::{EngineError, Modifiers, SurfacePoint, TerminalEngine};

/// Who answers a plain Ctrl+click on the terminal.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ControlClickOwner {
    /// The program receives it, as tmux does, or the window's selection gestures take it.
    #[default]
    Program,
    /// The window opens the link under it, and the program sees neither its press nor release.
    Window,
}

impl ControlClickOwner {
    /// The owner for an attachment whose session `multiplexer` keeps on the server's machine.
    #[must_use]
    pub const fn for_multiplexer(multiplexer: Option<TerminalMultiplexer>) -> Self {
        match multiplexer {
            Some(TerminalMultiplexer::HerdrCore) => Self::Window,
            Some(TerminalMultiplexer::Tmux) | None => Self::Program,
        }
    }
}

/// Whether `modifiers` are Ctrl alone among Shift, Ctrl, Alt, and Super, as tmux's `C-` mouse keys
/// match; lock keys do not count.
#[must_use]
pub fn is_control_only(modifiers: Modifiers) -> bool {
    modifiers & (Modifiers::SHIFT | Modifiers::CONTROL | Modifiers::ALT | Modifiers::SUPER)
        == Modifiers::CONTROL
}

/// What the terminal showed under a Ctrl+click, which `harbor desktop open-link` opens.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LinkClick {
    /// The hyperlink a program attached to the cell (OSC 8), which opens in preference to the
    /// text.
    pub hyperlink: Option<String>,
    /// The text of the clicked row.
    pub line: String,
    /// The clicked cell's zero-based display column within `line`.
    pub column: u16,
}

impl LinkClick {
    /// Reads the cell under `position` and its row from `engine`.
    pub(super) fn read(
        engine: &TerminalEngine,
        position: SurfacePoint,
    ) -> Result<Self, EngineError> {
        let at = engine.viewport_position(position);
        Ok(Self {
            hyperlink: engine.hyperlink_at(at)?,
            line: engine.viewport_row_text(at.row)?,
            column: at.column,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_herdr_core_attachments_leave_ctrl_clicks_to_the_window() {
        assert_eq!(
            ControlClickOwner::for_multiplexer(Some(TerminalMultiplexer::HerdrCore)),
            ControlClickOwner::Window
        );
        assert_eq!(
            ControlClickOwner::for_multiplexer(Some(TerminalMultiplexer::Tmux)),
            ControlClickOwner::Program
        );
        assert_eq!(
            ControlClickOwner::for_multiplexer(None),
            ControlClickOwner::Program
        );
    }

    #[test]
    fn ctrl_alone_opens_links_whatever_the_lock_keys() {
        assert!(is_control_only(Modifiers::CONTROL));
        assert!(is_control_only(
            Modifiers::CONTROL | Modifiers::CAPS_LOCK | Modifiers::NUM_LOCK
        ));
        assert!(!is_control_only(Modifiers::CONTROL | Modifiers::SHIFT));
        assert!(!is_control_only(Modifiers::CONTROL | Modifiers::ALT));
        assert!(!is_control_only(Modifiers::CONTROL | Modifiers::SUPER));
        assert!(!is_control_only(Modifiers::empty()));
    }
}
