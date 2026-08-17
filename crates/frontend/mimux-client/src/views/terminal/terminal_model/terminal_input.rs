//! Pure translation from UI key intents to PTY input bytes.

/// Delay before a held terminal key starts repetition.
pub(in crate::views::terminal) const TERMINAL_KEY_REPEAT_DELAY_MS: u32 = 150;
/// Interval between held terminal-key repetitions.
pub(in crate::views::terminal) const TERMINAL_KEY_REPEAT_INTERVAL_MS: u32 = 50;

/// Non-printable keys emitted by the keybar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalKey {
    Esc,
    Tab,
    Backspace,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
}

/// A sticky modifier armed on the keybar, applied to exactly one following key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalModifier {
    Ctrl,
    Alt,
}

/// Returns the VT-compatible bytes for a non-printable key.
pub fn terminal_key_bytes(key: TerminalKey) -> Vec<u8> {
    match key {
        TerminalKey::Esc => vec![0x1b],
        TerminalKey::Tab => vec![0x09],
        TerminalKey::Backspace => vec![0x7f],
        TerminalKey::Up => vec![0x1b, b'[', b'A'],
        TerminalKey::Down => vec![0x1b, b'[', b'B'],
        TerminalKey::Right => vec![0x1b, b'[', b'C'],
        TerminalKey::Left => vec![0x1b, b'[', b'D'],
        TerminalKey::Home => vec![0x1b, b'[', b'H'],
        TerminalKey::End => vec![0x1b, b'[', b'F'],
    }
}

/// Applies a modifier to one character.
///
/// Control maps ASCII letters to C0 bytes; Alt prefixes the encoded character with Escape.
pub fn apply_modifier(modifier: TerminalModifier, character: char) -> Vec<u8> {
    match modifier {
        TerminalModifier::Ctrl if character.is_ascii_alphabetic() => {
            vec![(character.to_ascii_uppercase() as u8) - 0x40]
        }
        TerminalModifier::Ctrl => character.to_string().into_bytes(),
        TerminalModifier::Alt => {
            let mut bytes = vec![0x1b];
            bytes.extend_from_slice(character.to_string().as_bytes());
            bytes
        }
    }
}

/// Applies an armed modifier to one ASCII character and always disarms it.
///
/// Paste and multi-byte input pass through unchanged.
pub fn apply_armed_modifier(
    armed_modifier: Option<TerminalModifier>,
    input_bytes: &[u8],
) -> (Vec<u8>, Option<TerminalModifier>) {
    match armed_modifier {
        Some(modifier) if input_bytes.len() == 1 && input_bytes[0].is_ascii() => {
            (apply_modifier(modifier, input_bytes[0] as char), None)
        }
        _ => (input_bytes.to_vec(), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_bytes_are_vt100() {
        assert_eq!(terminal_key_bytes(TerminalKey::Esc), vec![0x1b]);
        assert_eq!(terminal_key_bytes(TerminalKey::Tab), vec![0x09]);
        assert_eq!(terminal_key_bytes(TerminalKey::Backspace), vec![0x7f]);
        assert_eq!(terminal_key_bytes(TerminalKey::Up), b"\x1b[A".to_vec());
        assert_eq!(terminal_key_bytes(TerminalKey::Down), b"\x1b[B".to_vec());
        assert_eq!(terminal_key_bytes(TerminalKey::Right), b"\x1b[C".to_vec());
        assert_eq!(terminal_key_bytes(TerminalKey::Left), b"\x1b[D".to_vec());
        assert_eq!(terminal_key_bytes(TerminalKey::Home), b"\x1b[H".to_vec());
        assert_eq!(terminal_key_bytes(TerminalKey::End), b"\x1b[F".to_vec());
    }

    #[test]
    fn terminal_key_repeat_uses_the_phone_keybar_timing() {
        assert_eq!(TERMINAL_KEY_REPEAT_DELAY_MS, 150);
        assert_eq!(TERMINAL_KEY_REPEAT_INTERVAL_MS, 50);
    }

    #[test]
    fn ctrl_letter_maps_to_control_byte() {
        assert_eq!(apply_modifier(TerminalModifier::Ctrl, 'c'), vec![0x03]);
        assert_eq!(apply_modifier(TerminalModifier::Ctrl, 'a'), vec![0x01]);
        assert_eq!(apply_modifier(TerminalModifier::Ctrl, 'C'), vec![0x03]);
    }

    #[test]
    fn alt_prefixes_escape() {
        assert_eq!(apply_modifier(TerminalModifier::Alt, 'x'), vec![0x1b, b'x']);
    }

    #[test]
    fn rewrite_applies_then_disarms() {
        assert_eq!(
            apply_armed_modifier(Some(TerminalModifier::Ctrl), b"c"),
            (vec![0x03], None)
        );
        assert_eq!(
            apply_armed_modifier(Some(TerminalModifier::Alt), b"x"),
            (vec![0x1b, b'x'], None)
        );
    }

    #[test]
    fn rewrite_passthrough_when_unarmed() {
        assert_eq!(
            apply_armed_modifier(None, b"hello"),
            (b"hello".to_vec(), None)
        );
    }

    #[test]
    fn rewrite_passes_multibyte_through_even_when_alt_armed() {
        assert_eq!(
            apply_armed_modifier(Some(TerminalModifier::Alt), b"paste"),
            (b"paste".to_vec(), None)
        );
    }
}
