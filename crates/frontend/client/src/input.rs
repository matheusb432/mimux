//! Pure translation from UI key intents to PTY input bytes.

pub mod keybar;
pub mod mouse;
pub mod palette;
pub mod palette_model;

pub use palette_model::{NavTarget, PaletteAction, PaletteEntry, PaletteGroup, fuzzy_filter};

/// Non-printable keys emitted by the keybar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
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
pub enum Modifier {
    Ctrl,
    Alt,
}

/// Returns the VT-compatible bytes for a non-printable key.
pub fn key_bytes(k: Key) -> Vec<u8> {
    match k {
        Key::Esc => vec![0x1b],
        Key::Tab => vec![0x09],
        Key::Backspace => vec![0x7f],
        Key::Up => vec![0x1b, b'[', b'A'],
        Key::Down => vec![0x1b, b'[', b'B'],
        Key::Right => vec![0x1b, b'[', b'C'],
        Key::Left => vec![0x1b, b'[', b'D'],
        Key::Home => vec![0x1b, b'[', b'H'],
        Key::End => vec![0x1b, b'[', b'F'],
    }
}

/// Applies a modifier to one character.
///
/// Control maps ASCII letters to C0 bytes; Alt prefixes the encoded character with Escape.
pub fn apply_modifier(m: Modifier, ch: char) -> Vec<u8> {
    match m {
        Modifier::Ctrl if ch.is_ascii_alphabetic() => {
            vec![(ch.to_ascii_uppercase() as u8) - 0x40]
        }
        Modifier::Ctrl => ch.to_string().into_bytes(),
        Modifier::Alt => {
            let mut out = vec![0x1b];
            out.extend_from_slice(ch.to_string().as_bytes());
            out
        }
    }
}

/// Applies an armed modifier to one ASCII character and always disarms it.
///
/// Paste and multi-byte input pass through unchanged.
pub fn rewrite(armed: Option<Modifier>, data: &[u8]) -> (Vec<u8>, Option<Modifier>) {
    match armed {
        Some(m) if data.len() == 1 && data[0].is_ascii() => {
            (apply_modifier(m, data[0] as char), None)
        }
        _ => (data.to_vec(), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_bytes_are_vt100() {
        assert_eq!(key_bytes(Key::Esc), vec![0x1b]);
        assert_eq!(key_bytes(Key::Tab), vec![0x09]);
        assert_eq!(key_bytes(Key::Backspace), vec![0x7f]);
        assert_eq!(key_bytes(Key::Up), b"\x1b[A".to_vec());
        assert_eq!(key_bytes(Key::Down), b"\x1b[B".to_vec());
        assert_eq!(key_bytes(Key::Right), b"\x1b[C".to_vec());
        assert_eq!(key_bytes(Key::Left), b"\x1b[D".to_vec());
        assert_eq!(key_bytes(Key::Home), b"\x1b[H".to_vec());
        assert_eq!(key_bytes(Key::End), b"\x1b[F".to_vec());
    }

    #[test]
    fn ctrl_letter_maps_to_control_byte() {
        assert_eq!(apply_modifier(Modifier::Ctrl, 'c'), vec![0x03]);
        assert_eq!(apply_modifier(Modifier::Ctrl, 'a'), vec![0x01]);
        assert_eq!(apply_modifier(Modifier::Ctrl, 'C'), vec![0x03]); // case-insensitive
    }

    #[test]
    fn alt_prefixes_escape() {
        assert_eq!(apply_modifier(Modifier::Alt, 'x'), vec![0x1b, b'x']);
    }

    #[test]
    fn rewrite_applies_then_disarms() {
        assert_eq!(rewrite(Some(Modifier::Ctrl), b"c"), (vec![0x03], None));
        assert_eq!(rewrite(Some(Modifier::Alt), b"x"), (vec![0x1b, b'x'], None));
    }

    #[test]
    fn rewrite_passthrough_when_unarmed() {
        assert_eq!(rewrite(None, b"hello"), (b"hello".to_vec(), None));
    }

    #[test]
    fn rewrite_passes_multibyte_through_even_when_alt_armed() {
        assert_eq!(
            rewrite(Some(Modifier::Alt), b"paste"),
            (b"paste".to_vec(), None)
        );
    }
}
