//! Pure input core (no web APIs): translate UI key intents into the raw byte
//! sequences a PTY expects, and apply sticky modifiers to the next typed char.
//! Host-tested with plain `cargo test` (mirrors `transport.rs`).

pub mod keybar;
pub mod mouse;
pub mod palette;
pub mod palette_model;

pub use palette_model::{NavTarget, PaletteAction, PaletteEntry, PaletteGroup, fuzzy_filter};

/// A non-printable key the keybar can emit. Printable keys come from the OS
/// soft keyboard; paging is scroll, not bytes, so it is intentionally absent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Esc,
    Tab,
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

/// The raw bytes a [`Key`] sends to the PTY (xterm default / VT100).
pub fn key_bytes(k: Key) -> Vec<u8> {
    match k {
        Key::Esc => vec![0x1b],
        Key::Tab => vec![0x09],
        Key::Up => vec![0x1b, b'[', b'A'],
        Key::Down => vec![0x1b, b'[', b'B'],
        Key::Right => vec![0x1b, b'[', b'C'],
        Key::Left => vec![0x1b, b'[', b'D'],
        Key::Home => vec![0x1b, b'[', b'H'],
        Key::End => vec![0x1b, b'[', b'F'],
    }
}

/// Combine a modifier with a character into the bytes a PTY expects.
/// `Ctrl + ascii-letter` → the C0 control byte (`c` → `0x03`); `Ctrl + other`
/// passes the char through unchanged; `Alt + ch` → ESC-prefixed (meta).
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

/// Apply the armed modifier (if any) to the next `data` coming from xterm's
/// `onData`, returning the rewritten bytes and the new armed state (always
/// disarmed — sticky modifiers consume exactly one key). A single ASCII char is
/// combined; anything else (paste, multi-byte, or no modifier) passes through.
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
