//! The shown cursor's blink phase, after Ghostty 1.4.0's renderer thread
//! (`src/renderer/Thread.zig`): a blinking cursor toggles every [`CURSOR_BLINK_INTERVAL`] while
//! the surface has focus, and gaining focus or receiving output shows it and restarts the
//! interval. Typing restarts it through the program's echo, as in Ghostty. The timer runs only
//! while the drawn cursor blinks and the surface has focus.

use std::time::{Duration, Instant};

use mimux_gui::terminal_cells::CursorView;

/// Ghostty 1.4.0's `CURSOR_BLINK_INTERVAL` in `src/renderer/Thread.zig`.
const CURSOR_BLINK_INTERVAL: Duration = Duration::from_millis(600);
/// Ghostty 1.4.0's `processOutputLocked` in `src/termio/Termio.zig` restarts the blink on
/// output at most this often, so a flood of output does not reset it continuously.
const CURSOR_BLINK_OUTPUT_RESET_INTERVAL_MIN: Duration = Duration::from_millis(500);

#[derive(Debug)]
pub(super) struct CursorBlink {
    focused: bool,
    /// Whether the last drawn frame shows a blinking cursor.
    blinking: bool,
    visible: bool,
    /// When the cursor next toggles, while the timer runs.
    next_toggle: Option<Instant>,
    reset_at: Option<Instant>,
}

impl Default for CursorBlink {
    fn default() -> Self {
        Self {
            focused: false,
            blinking: false,
            visible: true,
            next_toggle: None,
            reset_at: None,
        }
    }
}

impl CursorBlink {
    pub(super) const fn view(&self) -> CursorView {
        CursorView {
            focused: self.focused,
            blink_visible: self.visible,
        }
    }

    /// Follows the surface's focus; returns whether it changed.
    pub(super) fn set_focused(&mut self, focused: bool, now: Instant) -> bool {
        if std::mem::replace(&mut self.focused, focused) == focused {
            return false;
        }
        self.stop();
        self.sync(now);
        true
    }

    /// Follows whether the frame just drawn shows a blinking cursor.
    pub(super) fn set_blinking(&mut self, blinking: bool, now: Instant) {
        self.blinking = blinking;
        self.sync(now);
    }

    /// Shows the cursor and restarts the interval, at most once per
    /// [`CURSOR_BLINK_OUTPUT_RESET_INTERVAL_MIN`]; returns whether that showed a hidden cursor.
    pub(super) fn output_arrived(&mut self, now: Instant) -> bool {
        if self.next_toggle.is_none() {
            return false;
        }
        let recently_reset = self.reset_at.is_some_and(|reset_at| {
            now.saturating_duration_since(reset_at) <= CURSOR_BLINK_OUTPUT_RESET_INTERVAL_MIN
        });
        if recently_reset {
            return false;
        }
        self.reset_at = Some(now);
        let was_hidden = !self.visible;
        self.stop();
        self.sync(now);
        was_hidden
    }

    /// When the cursor next toggles, while the timer runs.
    pub(super) const fn wake(&self) -> Option<Instant> {
        self.next_toggle
    }

    /// Toggles the cursor when its interval passed by `now`; returns whether it did.
    pub(super) fn advance(&mut self, now: Instant) -> bool {
        let Some(next) = self.next_toggle.filter(|next| *next <= now) else {
            return false;
        };
        self.visible = !self.visible;
        let mut following = next + CURSOR_BLINK_INTERVAL;
        if following <= now {
            following = now + CURSOR_BLINK_INTERVAL;
        }
        self.next_toggle = Some(following);
        true
    }

    /// Starts the timer, showing the cursor, when it should run and stops it when it should not.
    fn sync(&mut self, now: Instant) {
        let wanted = self.focused && self.blinking;
        if wanted == self.next_toggle.is_some() {
            return;
        }
        if !wanted {
            self.stop();
            return;
        }
        self.visible = true;
        self.next_toggle = Some(now + CURSOR_BLINK_INTERVAL);
    }

    /// Stops the timer and leaves the cursor shown.
    fn stop(&mut self) {
        self.next_toggle = None;
        self.visible = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_focused_blinking_cursor_toggles_each_interval_and_output_shows_it_again() {
        let start = Instant::now();
        let mut blink = CursorBlink::default();
        blink.set_focused(true, start);
        assert_eq!(blink.wake(), None);
        blink.set_blinking(true, start);
        assert_eq!(blink.wake(), Some(start + CURSOR_BLINK_INTERVAL));
        assert!(!blink.advance(start + CURSOR_BLINK_INTERVAL / 2));
        assert!(blink.advance(start + CURSOR_BLINK_INTERVAL));
        assert!(!blink.view().blink_visible);
        let output = start + CURSOR_BLINK_INTERVAL + Duration::from_millis(10);
        assert!(blink.output_arrived(output));
        assert!(blink.view().blink_visible);
        assert_eq!(blink.wake(), Some(output + CURSOR_BLINK_INTERVAL));
        assert!(!blink.output_arrived(output + Duration::from_millis(100)));
    }

    #[test]
    fn losing_focus_stops_the_timer_with_the_cursor_shown() {
        let start = Instant::now();
        let mut blink = CursorBlink::default();
        blink.set_focused(true, start);
        blink.set_blinking(true, start);
        blink.advance(start + CURSOR_BLINK_INTERVAL);
        assert!(blink.set_focused(false, start + CURSOR_BLINK_INTERVAL));
        assert_eq!(blink.wake(), None);
        assert!(blink.view().blink_visible);
        assert!(!blink.view().focused);
    }
}
