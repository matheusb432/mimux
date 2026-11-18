//! Ctrl+clicks that open links: tmux on this machine opens them itself through its configuration,
//! so its clicks reach the program, while on herdr-core tabs and every tab on another host the
//! window opens the link under a Ctrl+click it keeps from the program, as tmux's
//! `C-MouseUp1Pane` binding does, so links open on this machine.

use mimux_models::TerminalMultiplexer;
use mimux_terminal_engine::{EngineError, Modifiers, SurfacePoint, TerminalEngine};
use mimux_wire::terminal::TerminalTarget;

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
    /// The owner for an attachment to `target`, whose server names the `multiplexer` that keeps
    /// its sessions on this machine.
    #[must_use]
    pub fn for_attachment(
        target: &TerminalTarget,
        multiplexer: Option<TerminalMultiplexer>,
    ) -> Self {
        let on_another_host =
            matches!(target, TerminalTarget::Named(session) if session.host().is_some());
        if on_another_host || multiplexer == Some(TerminalMultiplexer::HerdrCore) {
            Self::Window
        } else {
            Self::Program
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
    use mimux_models::{HostSession, RemoteHost, SessionName};

    use super::*;

    #[test]
    fn herdr_core_and_other_hosts_attachments_leave_ctrl_clicks_to_the_window() {
        let name = || SessionName::try_new("work".to_owned()).unwrap();
        let local = TerminalTarget::Named(HostSession::local(name()));
        let remote = TerminalTarget::Named(HostSession::remote(
            RemoteHost::try_new("gus".to_owned()).unwrap(),
            name(),
        ));
        let owner = ControlClickOwner::for_attachment;
        let (herdr_core, tmux) = (
            Some(TerminalMultiplexer::HerdrCore),
            Some(TerminalMultiplexer::Tmux),
        );
        assert_eq!(owner(&local, herdr_core), ControlClickOwner::Window);
        assert_eq!(owner(&local, tmux), ControlClickOwner::Program);
        assert_eq!(owner(&local, None), ControlClickOwner::Program);
        assert_eq!(
            owner(&TerminalTarget::Picker, None),
            ControlClickOwner::Program
        );
        for multiplexer in [herdr_core, tmux, None] {
            assert_eq!(owner(&remote, multiplexer), ControlClickOwner::Window);
        }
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
