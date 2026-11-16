//! Physical keys from Linux XKB keycodes.
//!
//! The table follows Ghostty 1.4.0's `src/input/keycodes.zig`, which takes its XKB column from
//! Chromium's `ui/events/keycodes/dom/dom_code_data.inc`.

use crate::input::Key;

/// XKB keycodes, which are evdev codes plus 8, sorted for binary search.
#[rustfmt::skip]
const XKB_KEYS: [(u32, Key); 143] = [
    (9, Key::Escape), (10, Key::Digit1), (11, Key::Digit2), (12, Key::Digit3),
    (13, Key::Digit4), (14, Key::Digit5), (15, Key::Digit6), (16, Key::Digit7),
    (17, Key::Digit8), (18, Key::Digit9), (19, Key::Digit0), (20, Key::Minus),
    (21, Key::Equal), (22, Key::Backspace), (23, Key::Tab), (24, Key::Q), (25, Key::W),
    (26, Key::E), (27, Key::R), (28, Key::T), (29, Key::Y), (30, Key::U), (31, Key::I),
    (32, Key::O), (33, Key::P), (34, Key::BracketLeft), (35, Key::BracketRight),
    (36, Key::Enter), (37, Key::ControlLeft), (38, Key::A), (39, Key::S), (40, Key::D),
    (41, Key::F), (42, Key::G), (43, Key::H), (44, Key::J), (45, Key::K), (46, Key::L),
    (47, Key::Semicolon), (48, Key::Quote), (49, Key::Backquote), (50, Key::ShiftLeft),
    (51, Key::Backslash), (52, Key::Z), (53, Key::X), (54, Key::C), (55, Key::V),
    (56, Key::B), (57, Key::N), (58, Key::M), (59, Key::Comma), (60, Key::Period),
    (61, Key::Slash), (62, Key::ShiftRight), (63, Key::NumpadMultiply), (64, Key::AltLeft),
    (65, Key::Space), (66, Key::CapsLock), (67, Key::F1), (68, Key::F2), (69, Key::F3),
    (70, Key::F4), (71, Key::F5), (72, Key::F6), (73, Key::F7), (74, Key::F8),
    (75, Key::F9), (76, Key::F10), (77, Key::NumLock), (78, Key::ScrollLock),
    (79, Key::Numpad7), (80, Key::Numpad8), (81, Key::Numpad9), (82, Key::NumpadSubtract),
    (83, Key::Numpad4), (84, Key::Numpad5), (85, Key::Numpad6), (86, Key::NumpadAdd),
    (87, Key::Numpad1), (88, Key::Numpad2), (89, Key::Numpad3), (90, Key::Numpad0),
    (91, Key::NumpadDecimal), (94, Key::IntlBackslash), (95, Key::F11), (96, Key::F12),
    (97, Key::IntlRo), (100, Key::Convert), (101, Key::KanaMode), (102, Key::NonConvert),
    (104, Key::NumpadEnter), (105, Key::ControlRight), (106, Key::NumpadDivide),
    (107, Key::PrintScreen), (108, Key::AltRight), (110, Key::Home), (111, Key::ArrowUp),
    (112, Key::PageUp), (113, Key::ArrowLeft), (114, Key::ArrowRight), (115, Key::End),
    (116, Key::ArrowDown), (117, Key::PageDown), (118, Key::Insert), (119, Key::Delete),
    (121, Key::AudioVolumeMute), (122, Key::AudioVolumeDown), (123, Key::AudioVolumeUp),
    (124, Key::Power), (125, Key::NumpadEqual), (127, Key::Pause), (129, Key::NumpadComma),
    (132, Key::IntlYen), (133, Key::MetaLeft), (134, Key::MetaRight), (135, Key::ContextMenu),
    (141, Key::Copy), (143, Key::Paste), (145, Key::Cut), (146, Key::Help), (150, Key::Sleep),
    (151, Key::WakeUp), (163, Key::LaunchMail), (169, Key::Eject), (171, Key::MediaTrackNext),
    (172, Key::MediaPlayPause), (173, Key::MediaTrackPrevious), (174, Key::MediaStop),
    (179, Key::MediaSelect), (187, Key::NumpadParenLeft), (188, Key::NumpadParenRight),
    (191, Key::F13), (192, Key::F14), (193, Key::F15), (194, Key::F16), (195, Key::F17),
    (196, Key::F18), (197, Key::F19), (198, Key::F20), (199, Key::F21), (200, Key::F22),
    (201, Key::F23), (202, Key::F24),
];

impl Key {
    /// The key at an XKB keycode's position, such as a GDK key event's hardware keycode;
    /// [`Key::Unidentified`] for codes without a key.
    #[must_use]
    pub fn from_xkb_keycode(keycode: u32) -> Self {
        XKB_KEYS
            .binary_search_by_key(&keycode, |(code, _)| *code)
            .ok()
            .and_then(|index| XKB_KEYS.get(index))
            .map_or(Self::Unidentified, |(_, key)| *key)
    }

    /// Whether the key is Shift, Control, Alt, or Super on either side.
    #[must_use]
    pub fn is_modifier(self) -> bool {
        matches!(
            self,
            Self::ShiftLeft
                | Self::ShiftRight
                | Self::ControlLeft
                | Self::ControlRight
                | Self::AltLeft
                | Self::AltRight
                | Self::MetaLeft
                | Self::MetaRight
        )
    }

    /// Whether the key is a writing system key, whose meaning the keyboard layout decides
    /// (W3C UI Events `KeyboardEvent` code values, section 3.1.1).
    ///
    /// Ghostty lets XKB remap every other key, such as Caps Lock swapped with Escape, but keeps
    /// the physical position of these, which non-Latin layouts reassign.
    #[must_use]
    pub fn is_writing_system(self) -> bool {
        matches!(
            self,
            Self::Backquote
                | Self::Backslash
                | Self::BracketLeft
                | Self::BracketRight
                | Self::Comma
                | Self::Digit0
                | Self::Digit1
                | Self::Digit2
                | Self::Digit3
                | Self::Digit4
                | Self::Digit5
                | Self::Digit6
                | Self::Digit7
                | Self::Digit8
                | Self::Digit9
                | Self::Equal
                | Self::IntlBackslash
                | Self::IntlRo
                | Self::IntlYen
                | Self::A
                | Self::B
                | Self::C
                | Self::D
                | Self::E
                | Self::F
                | Self::G
                | Self::H
                | Self::I
                | Self::J
                | Self::K
                | Self::L
                | Self::M
                | Self::N
                | Self::O
                | Self::P
                | Self::Q
                | Self::R
                | Self::S
                | Self::T
                | Self::U
                | Self::V
                | Self::W
                | Self::X
                | Self::Y
                | Self::Z
                | Self::Minus
                | Self::Period
                | Self::Quote
                | Self::Semicolon
                | Self::Slash
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keycodes_are_sorted_and_name_us_positions() {
        assert!(XKB_KEYS.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert_eq!(Key::from_xkb_keycode(38), Key::A);
        assert_eq!(Key::from_xkb_keycode(9), Key::Escape);
        assert_eq!(Key::from_xkb_keycode(36), Key::Enter);
        assert_eq!(Key::from_xkb_keycode(111), Key::ArrowUp);
        assert_eq!(Key::from_xkb_keycode(0), Key::Unidentified);
    }
}
