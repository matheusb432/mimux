//! Browser control directions and key repetition.

use mimux_models::TerminalNamedKey;
use mimux_wire::terminal::input::TerminalKey;

use crate::shared::ui::cardinal_direction::CardinalDirection;

/// Delay before a held terminal key starts repetition.
pub(in crate::views::terminal) const TERMINAL_KEY_REPEAT_DELAY_MS: u32 = 150;
/// Interval between held terminal-key repetitions.
pub(in crate::views::terminal) const TERMINAL_KEY_REPEAT_INTERVAL_MS: u32 = 50;

pub(in crate::views::terminal) const fn terminal_arrow_key(
    direction: CardinalDirection,
) -> TerminalKey {
    TerminalKey::Named(match direction {
        CardinalDirection::Up => TerminalNamedKey::ArrowUp,
        CardinalDirection::Right => TerminalNamedKey::ArrowRight,
        CardinalDirection::Down => TerminalNamedKey::ArrowDown,
        CardinalDirection::Left => TerminalNamedKey::ArrowLeft,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_key_repeat_uses_the_phone_keybar_timing() {
        assert_eq!(TERMINAL_KEY_REPEAT_DELAY_MS, 150);
        assert_eq!(TERMINAL_KEY_REPEAT_INTERVAL_MS, 50);
    }

    #[test]
    fn cardinal_directions_select_terminal_arrow_keys() {
        for (direction, expected) in [
            (
                CardinalDirection::Up,
                TerminalKey::Named(TerminalNamedKey::ArrowUp),
            ),
            (
                CardinalDirection::Right,
                TerminalKey::Named(TerminalNamedKey::ArrowRight),
            ),
            (
                CardinalDirection::Down,
                TerminalKey::Named(TerminalNamedKey::ArrowDown),
            ),
            (
                CardinalDirection::Left,
                TerminalKey::Named(TerminalNamedKey::ArrowLeft),
            ),
        ] {
            assert_eq!(terminal_arrow_key(direction), expected);
        }
    }
}
